import crypto from "node:crypto";
import fs from "node:fs";
import { artifactChunks, GITHUB_HOSTS } from "./artifact-download.mjs";

const DISTRIBUTION_PATH = new URL("../../config/distribution.json", import.meta.url);

function fail(message) {
  console.error(message);
  process.exitCode = 1;
}

async function digestUrl(url, maximumSize) {
  const hash = crypto.createHash("sha256");
  let size = 0;

  for await (const chunk of artifactChunks(url, maximumSize, GITHUB_HOSTS)) {
    size += chunk.length;
    hash.update(chunk);
  }

  return {
    sha256: hash.digest("hex"),
    size,
  };
}

function releaseArchives(distribution) {
  return Object.entries(distribution.channels ?? {})
    .flatMap(([channelName, channel]) => {
      const archives = channel?.releaseArchives ?? {};
      return Object.entries(archives).map(([archiveName, archive]) => ({
        archive,
        archiveName,
        channelName,
      }));
    });
}

const distribution = JSON.parse(fs.readFileSync(DISTRIBUTION_PATH, "utf8"));
const archives = releaseArchives(distribution);

if (archives.length === 0) {
  fail("No releaseArchives entries found in config/distribution.json");
}

for (const { archive, archiveName, channelName } of archives) {
  const label = `${channelName}.${archiveName}`;

  if (typeof archive?.url !== "string" || archive.url.length === 0) {
    fail(`${label}: missing url`);
    continue;
  }

  if (!Number.isSafeInteger(archive.size) || archive.size <= 0) {
    fail(`${label}: invalid size`);
    continue;
  }

  if (typeof archive.sha256 !== "string" || !/^[a-f0-9]{64}$/i.test(archive.sha256)) {
    fail(`${label}: invalid sha256`);
    continue;
  }

  try {
    const actual = await digestUrl(archive.url, archive.size);
    const sizeMatches = actual.size === archive.size;
    const hashMatches = actual.sha256.toLowerCase() === archive.sha256.toLowerCase();

    if (!sizeMatches || !hashMatches) {
      fail([
        `${label}: asset metadata mismatch`,
        `  url: ${archive.url}`,
        `  expected size: ${archive.size}`,
        `  actual size:   ${actual.size}`,
        `  expected sha:  ${archive.sha256}`,
        `  actual sha:    ${actual.sha256}`,
      ].join("\n"));
      continue;
    }

    console.log(`${label}: ok (${actual.size} bytes, ${actual.sha256})`);
  } catch (error) {
    fail(`${label}: download/verification failed (${archive.url}): ${error.message}`);
  }
}
