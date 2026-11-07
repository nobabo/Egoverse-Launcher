use crate::*;

pub(crate) fn download_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 8 {
            return attempt.error("다운로드 redirect 횟수가 제한을 초과했습니다.");
        }
        match validate_download_url(attempt.url().as_str()) {
            Ok(_) => attempt.follow(),
            Err(error) => attempt.error(error),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn redirects_are_rejected_before_the_target_receives_a_connection() {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let target_url = format!("http://{}/blocked", target.local_addr().unwrap());
        let source = TcpListener::bind("127.0.0.1:0").unwrap();
        let source_url = format!("http://{}/redirect", source.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = source.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            write!(stream, "HTTP/1.1 302 Found\r\nLocation: {target_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        // Only the local test's first request bypasses the production HTTPS validator.
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .redirect(download_redirect_policy())
            .build()
            .unwrap();
        assert!(client.get(source_url).send().is_err());
        server.join().unwrap();
        assert!(matches!(target.accept(), Err(error) if error.kind() == io::ErrorKind::WouldBlock));
    }

    #[test]
    fn download_hosts_ports_credentials_and_schemes_are_checked() {
        for url in [
            "http://github.com/file",
            "https://github.com.evil.invalid/file",
            "https://github.com:444/file",
            "https://user:password@github.com/file",
        ] {
            assert!(validate_download_url(url).is_err());
        }
        assert!(validate_download_url("https://release-assets.githubusercontent.com/file").is_ok());
        assert!(validate_download_url("https://libraries.minecraft.net/file").is_ok());
    }
}
