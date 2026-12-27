use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct LangEntry {
    pub label: String,
    pub shortcut: Option<char>,
}

impl LangEntry {
    pub fn display(&self) -> String {
        match self.shortcut {
            Some(c) => format!("{} ({})", self.label, c),
            None => self.label.clone(),
        }
    }
}

pub struct LangManager {
    pub current_lang: String,
    pub available_langs: Vec<String>,
    entries: HashMap<String, LangEntry>,
}

impl LangManager {
    pub fn new(initial_lang: &str) -> Self {
        let available_langs = Self::available_languages();
        let mut mgr = Self {
            current_lang: "default".to_string(),
            available_langs,
            entries: HashMap::new(),
        };
        mgr.set_language(initial_lang);
        mgr
    }

    pub fn lang_dir() -> PathBuf {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let candidate = dir.join("language");
                if candidate.is_dir() {
                    return candidate;
                }
            }
        }
        let local = PathBuf::from("language");
        if local.is_dir() {
            return local;
        }
        let src_local = PathBuf::from("src/language");
        if src_local.is_dir() {
            return src_local;
        }
        let sys = PathBuf::from("/usr/share/sparkmpv/language");
        if sys.is_dir() {
            return sys;
        }
        src_local
    }

    pub fn available_languages() -> Vec<String> {
        let mut langs = Vec::new();
        if let Ok(read_dir) = fs::read_dir(Self::lang_dir()) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("lang") {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        langs.push(stem.to_string());
                    }
                }
            }
        }
        if !langs.iter().any(|l| l == "default") {
            langs.push("default".to_string());
        }
        langs.sort_by(|a, b| match (a.as_str() == "default", b.as_str() == "default") {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.to_lowercase().cmp(&b.to_lowercase()),
        });
        langs
    }

    fn split_label_and_shortcut(raw: &str) -> (String, Option<char>) {
        let trimmed = raw.trim();
        if trimmed.ends_with(41 as char) {
            if let Some(open_idx) = trimmed.rfind(40 as char) {
                let before = &trimmed[..open_idx];
                let inside = &trimmed[open_idx + 1..trimmed.len() - 1];
                let mut chars = inside.chars();
                if before.ends_with(char::is_whitespace)
                    && let (Some(ch), None) = (chars.next(), chars.next())
                {
                    let label = before.trim_end().to_string();
                    return (label, Some(ch));
                }
            }
        }
        (trimmed.to_string(), None)
    }

    fn parse_content(&mut self, content: &str) {
        self.entries.clear();
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(35 as char) || line.starts_with(59 as char) {
                continue;
            }
            if let Some((left, right)) = line.split_once(61 as char) {
                let key_raw = left.trim();
                let val_raw = right.trim();
                if key_raw.is_empty() {
                    continue;
                }
                let (_, orig_shortcut) = Self::split_label_and_shortcut(key_raw);
                let (trans_label, trans_shortcut) = Self::split_label_and_shortcut(val_raw);
                let final_label = if trans_label.is_empty() {
                    Self::split_label_and_shortcut(key_raw).0
                } else {
                    trans_label
                };
                let final_shortcut = trans_shortcut.or(orig_shortcut);
                self.entries.insert(
                    key_raw.to_string(),
                    LangEntry {
                        label: final_label,
                        shortcut: final_shortcut,
                    },
                );
            }
        }
    }

    pub fn load_language(&mut self, lang_name: &str) {
        self.set_language(lang_name);
    }

    pub fn set_language(&mut self, lang_name: &str) {
        self.available_langs = Self::available_languages();
        let file_path = Self::lang_dir().join(format!("{}.lang", lang_name));
        if let Ok(content) = fs::read_to_string(&file_path) {
            self.parse_content(&content);
            self.current_lang = lang_name.to_string();
        } else {
            self.entries.clear();
            self.current_lang = "default".to_string();
        }
    }

    pub fn entry(&self, key: &str) -> LangEntry {
        if let Some(e) = self.entries.get(key) {
            e.clone()
        } else {
            let (label, shortcut) = Self::split_label_and_shortcut(key);
            LangEntry { label, shortcut }
        }
    }

    pub fn t(&self, key: &str) -> String {
        self.entry(key).display()
    }
}
