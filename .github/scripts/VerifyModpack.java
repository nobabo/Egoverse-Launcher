import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.zip.*;
import com.google.gson.*;
import com.google.gson.stream.JsonReader;
import net.fabricmc.loader.api.Version;
import net.fabricmc.loader.api.metadata.version.VersionPredicate;

class VerifyModpack {
    record Mod(String id, String version, JsonObject metadata, String path) {}
    static final Map<String, Mod> mods = new TreeMap<>();

    static JsonObject json(String text) {
        var reader = new JsonReader(new StringReader(text));
        reader.setStrictness(Strictness.LENIENT);
        return JsonParser.parseReader(reader).getAsJsonObject();
    }

    static void inspect(byte[] bytes, String path) throws Exception {
        var entries = new HashMap<String, byte[]>();
        try (var zip = new ZipInputStream(new ByteArrayInputStream(bytes))) {
            ZipEntry entry;
            while ((entry = zip.getNextEntry()) != null) {
                if (entry.getName().equals("fabric.mod.json") || entry.getName().endsWith(".jar")) {
                    entries.put(entry.getName(), zip.readAllBytes());
                }
            }
        }
        var data = entries.get("fabric.mod.json");
        if (data == null) throw new IllegalStateException("Missing fabric.mod.json: " + path);
        var metadata = json(new String(data, java.nio.charset.StandardCharsets.UTF_8));
        if (metadata.has("environment") && metadata.get("environment").getAsString().equals("server")) return;
        var mod = new Mod(metadata.get("id").getAsString(), metadata.get("version").getAsString(), metadata, path);
        var existing = mods.get(mod.id);
        if (existing == null || Version.parse(mod.version).compareTo(Version.parse(existing.version)) > 0) mods.put(mod.id, mod);
        if (metadata.has("provides")) for (var provided : metadata.getAsJsonArray("provides")) mods.putIfAbsent(provided.getAsString(), mod);
        if (metadata.has("jars")) for (var nested : metadata.getAsJsonArray("jars")) {
            String name = nested.getAsJsonObject().get("file").getAsString();
            var nestedBytes = entries.get(name);
            if (nestedBytes == null) throw new IllegalStateException("Missing nested JAR: " + path + "!/" + name);
            inspect(nestedBytes, path + "!/" + name);
        }
    }

    static boolean matches(Version version, JsonElement requirement) throws Exception {
        if (requirement.isJsonArray()) {
            for (var option : requirement.getAsJsonArray()) if (matches(version, option)) return true;
            return false;
        }
        return VersionPredicate.parse(requirement.getAsString()).test(version);
    }

    public static void main(String[] args) throws Exception {
        var spec = json(Files.readString(Path.of("config/distribution.sources.json")));
        inspect(Files.readAllBytes(Path.of(args[0])), "fabric-loader.jar");
        int roots = 0;
        for (var file : spec.getAsJsonArray("files")) {
            var source = file.getAsJsonObject();
            if (!source.get("kind").getAsString().equals("mod")) continue;
            String filename = Path.of(source.get("targetPath").getAsString()).getFileName().toString();
            inspect(Files.readAllBytes(Path.of(".files/mods", filename)), filename);
            roots++;
        }
        mods.put("minecraft", new Mod("minecraft", spec.get("minecraftVersion").getAsString(), new JsonObject(), "builtin"));
        mods.put("java", new Mod("java", String.valueOf(Runtime.version().feature()), new JsonObject(), "builtin"));
        var failures = new ArrayList<String>();
        for (var mod : new HashSet<>(mods.values())) {
            if (mod.metadata.has("depends")) for (var entry : mod.metadata.getAsJsonObject("depends").entrySet()) {
                var dependency = mods.get(entry.getKey());
                if (dependency == null || !matches(Version.parse(dependency.version), entry.getValue())) {
                    failures.add(mod.id + " requires " + entry.getKey() + " " + entry.getValue() + ", installed " + (dependency == null ? "MISSING" : dependency.version));
                }
            }
            if (mod.metadata.has("breaks")) for (var entry : mod.metadata.getAsJsonObject("breaks").entrySet()) {
                var conflict = mods.get(entry.getKey());
                if (conflict != null && matches(Version.parse(conflict.version), entry.getValue())) {
                    failures.add(mod.id + " conflicts with " + conflict.id + " " + conflict.version + " (" + entry.getValue() + ")");
                }
            }
        }
        if (!failures.isEmpty()) {
            failures.forEach(System.err::println);
            throw new IllegalStateException(failures.size() + " Fabric dependency errors");
        }
        System.out.println("Verified " + roots + " mod JARs and " + mods.size() + " root/nested/builtin mod IDs with Fabric's version predicates.");
    }
}
