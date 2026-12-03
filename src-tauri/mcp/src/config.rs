use std::net::SocketAddr;
use std::path::PathBuf;

use url::Url;

#[derive(Clone, PartialEq, Eq)]
pub struct NasConfig {
    pub url: String,
    pub user: String,
    pub password: String,
    pub proxy: Option<String>,
}

impl std::fmt::Debug for NasConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NasConfig")
            .field("url", &self.url)
            .field("user", &self.user)
            .field("password", &"***")
            .field("proxy", &self.proxy)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Config {
    pub data_dir: PathBuf,
    pub state_dir: PathBuf,
    pub listen: SocketAddr,
    pub author: String,
    pub nas: Option<NasConfig>,
    /// The public https address (Tailscale Funnel). Setting it turns OAuth on for `/mcp`.
    pub public_url: Option<Url>,
    /// Argon2id PHC string of the owner's passphrase. Required with `public_url`.
    pub passphrase_hash: Option<String>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("data_dir", &self.data_dir)
            .field("state_dir", &self.state_dir)
            .field("listen", &self.listen)
            .field("author", &self.author)
            .field("nas", &self.nas)
            .field("public_url", &self.public_url)
            .field(
                "passphrase_hash",
                &self.passphrase_hash.as_ref().map(|_| "***"),
            )
            .finish()
    }
}

const DEFAULT_LISTEN: &str = "127.0.0.1:8787";
const DEFAULT_AUTHOR: &str = "Claude";

impl Config {
    /// POWERTODO_MCP_DATA_DIR (required), POWERTODO_MCP_STATE_DIR (required),
    /// POWERTODO_MCP_LISTEN (default 127.0.0.1:8787), POWERTODO_MCP_AUTHOR (default "Claude"),
    /// POWERTODO_NAS_URL / POWERTODO_NAS_USER / POWERTODO_NAS_PASSWORD (all three or none),
    /// POWERTODO_NAS_PROXY (optional, e.g. socks5h://127.0.0.1:1055),
    /// POWERTODO_MCP_PUBLIC_URL (optional, https, no path) with POWERTODO_MCP_PASSPHRASE_HASH.
    pub fn from_env() -> Result<Config, String> {
        Config::from_vars(|k| std::env::var(k).ok())
    }

    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Config, String> {
        // Empty values count as unset.
        let get = |k: &str| get(k).filter(|v| !v.trim().is_empty());
        let required = |k: &str| get(k).ok_or_else(|| format!("{k} is required"));
        let data_dir = PathBuf::from(required("POWERTODO_MCP_DATA_DIR")?);
        let state_dir = PathBuf::from(required("POWERTODO_MCP_STATE_DIR")?);
        let listen_text = get("POWERTODO_MCP_LISTEN").unwrap_or_else(|| DEFAULT_LISTEN.into());
        let listen: SocketAddr = listen_text
            .parse()
            .map_err(|e| format!("POWERTODO_MCP_LISTEN is not an address ({listen_text}): {e}"))?;
        let author = get("POWERTODO_MCP_AUTHOR").unwrap_or_else(|| DEFAULT_AUTHOR.into());

        let url = get("POWERTODO_NAS_URL");
        let user = get("POWERTODO_NAS_USER");
        let password = get("POWERTODO_NAS_PASSWORD");
        let nas = match (url, user, password) {
            (None, None, None) => None,
            (Some(url), Some(user), Some(password)) => Some(NasConfig {
                url,
                user,
                password,
                proxy: get("POWERTODO_NAS_PROXY"),
            }),
            (url, user, password) => {
                let missing: Vec<&str> = [
                    ("POWERTODO_NAS_URL", url.is_none()),
                    ("POWERTODO_NAS_USER", user.is_none()),
                    ("POWERTODO_NAS_PASSWORD", password.is_none()),
                ]
                .into_iter()
                .filter(|(_, m)| *m)
                .map(|(k, _)| k)
                .collect();
                return Err(format!(
                    "POWERTODO_NAS_URL, POWERTODO_NAS_USER and POWERTODO_NAS_PASSWORD must be set together; missing: {}",
                    missing.join(", ")
                ));
            }
        };
        let public_url = match get("POWERTODO_MCP_PUBLIC_URL") {
            Some(text) => Some(parse_public_url(&text)?),
            None => None,
        };
        let passphrase_hash = get("POWERTODO_MCP_PASSPHRASE_HASH").map(|h| h.trim().to_string());
        if let Some(hash) = &passphrase_hash
            && argon2::password_hash::phc::PasswordHash::new(hash).is_err()
        {
            return Err("POWERTODO_MCP_PASSPHRASE_HASH is not a PHC hash string; make it with `powertodo-mcp hash-passphrase`".into());
        }
        if public_url.is_some() && passphrase_hash.is_none() {
            return Err(
                "POWERTODO_MCP_PUBLIC_URL needs POWERTODO_MCP_PASSPHRASE_HASH (OAuth is required for a public address)".into(),
            );
        }
        Ok(Config {
            data_dir,
            state_dir,
            listen,
            author,
            nas,
            public_url,
            passphrase_hash,
        })
    }
}

/// https, a host, no path beyond `/`, no query, fragment or user info.
fn parse_public_url(text: &str) -> Result<Url, String> {
    let bad = |why: &str| format!("POWERTODO_MCP_PUBLIC_URL {why} ({text})");
    let url = Url::parse(text.trim()).map_err(|e| bad(&format!("is not a URL: {e}")))?;
    if url.scheme() != "https" {
        return Err(bad("must be https"));
    }
    if url.host_str().is_none() {
        return Err(bad("needs a host name"));
    }
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
        return Err(bad("must not have a path, query or fragment"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad("must not have user info"));
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> Result<Config, String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_vars(|k| m.get(k).cloned())
    }

    const BASE: [(&str, &str); 2] = [
        ("POWERTODO_MCP_DATA_DIR", "/data"),
        ("POWERTODO_MCP_STATE_DIR", "/state"),
    ];

    #[test]
    fn defaults() {
        let c = cfg(&BASE).unwrap();
        assert_eq!(c.data_dir, PathBuf::from("/data"));
        assert_eq!(c.state_dir, PathBuf::from("/state"));
        assert_eq!(c.listen, "127.0.0.1:8787".parse().unwrap());
        assert_eq!(c.author, "Claude");
        assert_eq!(c.nas, None);
    }

    #[test]
    fn missing_dirs_name_the_variable() {
        let e = cfg(&[("POWERTODO_MCP_STATE_DIR", "/s")]).unwrap_err();
        assert!(e.contains("POWERTODO_MCP_DATA_DIR"), "{e}");
        let e = cfg(&[("POWERTODO_MCP_DATA_DIR", "/d")]).unwrap_err();
        assert!(e.contains("POWERTODO_MCP_STATE_DIR"), "{e}");
    }

    #[test]
    fn overrides_and_bad_listen() {
        let mut v = BASE.to_vec();
        v.push(("POWERTODO_MCP_LISTEN", "127.0.0.1:9000"));
        v.push(("POWERTODO_MCP_AUTHOR", "Duet"));
        let c = cfg(&v).unwrap();
        assert_eq!(c.listen.port(), 9000);
        assert_eq!(c.author, "Duet");
        let mut v = BASE.to_vec();
        v.push(("POWERTODO_MCP_LISTEN", "nope"));
        assert!(cfg(&v).unwrap_err().contains("POWERTODO_MCP_LISTEN"));
    }

    #[test]
    fn partial_nas_settings_are_an_error() {
        for set in [
            vec![("POWERTODO_NAS_URL", "https://nas")],
            vec![
                ("POWERTODO_NAS_URL", "https://nas"),
                ("POWERTODO_NAS_USER", "u"),
            ],
            vec![("POWERTODO_NAS_PASSWORD", "p")],
        ] {
            let mut v = BASE.to_vec();
            v.extend(set);
            let e = cfg(&v).unwrap_err();
            assert!(e.contains("POWERTODO_NAS_"), "{e}");
        }
    }

    #[test]
    fn full_nas_settings() {
        let mut v = BASE.to_vec();
        v.extend([
            ("POWERTODO_NAS_URL", "https://nas"),
            ("POWERTODO_NAS_USER", "u"),
            ("POWERTODO_NAS_PASSWORD", "p"),
        ]);
        let n = cfg(&v).unwrap().nas.unwrap();
        assert_eq!(
            (n.url.as_str(), n.user.as_str(), n.password.as_str()),
            ("https://nas", "u", "p")
        );
        assert_eq!(n.proxy, None);
        v.push(("POWERTODO_NAS_PROXY", "socks5h://127.0.0.1:1055"));
        assert_eq!(
            cfg(&v).unwrap().nas.unwrap().proxy.as_deref(),
            Some("socks5h://127.0.0.1:1055")
        );
    }

    #[test]
    fn public_url_needs_a_hash_and_must_be_a_bare_https_origin() {
        let hash = crate::auth::hash_passphrase("a long enough passphrase").unwrap();
        let with = |url: &str, hash: Option<&str>| {
            let mut v = BASE.to_vec();
            v.push(("POWERTODO_MCP_PUBLIC_URL", url));
            if let Some(h) = hash {
                v.push(("POWERTODO_MCP_PASSPHRASE_HASH", h));
            }
            cfg(&v)
        };
        let c = with("https://mcp.example.test", Some(&hash)).unwrap();
        assert_eq!(c.public_url.unwrap().host_str(), Some("mcp.example.test"));
        assert_eq!(c.passphrase_hash.as_deref(), Some(hash.as_str()));
        assert!(with("https://mcp.example.test/", Some(&hash)).is_ok());
        let c = with("https://mcp.example.test:8443", Some(&hash)).unwrap();
        assert_eq!(c.public_url.unwrap().port(), Some(8443));
        let e = with("https://mcp.example.test", None).unwrap_err();
        assert!(e.contains("POWERTODO_MCP_PASSPHRASE_HASH"), "{e}");
        for bad in [
            "http://mcp.example.test",
            "https://mcp.example.test/mcp",
            "https://mcp.example.test/?x=1",
            "https://u@mcp.example.test",
            "nonsense",
        ] {
            let e = with(bad, Some(&hash)).unwrap_err();
            assert!(e.contains("POWERTODO_MCP_PUBLIC_URL"), "{bad}: {e}");
        }
        let e = with("https://mcp.example.test", Some("plain")).unwrap_err();
        assert!(e.contains("PHC"), "{e}");
        assert_eq!(cfg(&BASE).unwrap().public_url, None);
    }

    #[test]
    fn config_debug_hides_the_hash() {
        let hash = crate::auth::hash_passphrase("a long enough passphrase").unwrap();
        let mut v = BASE.to_vec();
        v.push(("POWERTODO_MCP_PUBLIC_URL", "https://mcp.example.test"));
        v.push(("POWERTODO_MCP_PASSPHRASE_HASH", hash.as_str()));
        let shown = format!("{:?}", cfg(&v).unwrap());
        assert!(!shown.contains("argon2id"), "{shown}");
    }

    #[test]
    fn nas_debug_hides_the_password() {
        let n = NasConfig {
            url: "https://nas".into(),
            user: "u".into(),
            password: "s3cret".into(),
            proxy: None,
        };
        let shown = format!("{n:?}");
        assert!(!shown.contains("s3cret"), "{shown}");
        assert!(shown.contains("password: \"***\""), "{shown}");
    }
}
