#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleKind { Include, Exclude }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterRule {
    pub kind: RuleKind,
    pub pattern: String,
    pub persistent: bool,
    pub raw_token: String,
}

fn normalize_pattern(pat: &str) -> String {
    let trimmed = pat.trim();
    if trimmed.contains('*') || trimmed.contains('?') {
        return trimmed.to_string();
    }
    if let Some(ext) = trimmed.strip_prefix('.') {
        if !ext.is_empty() && !ext.contains(' ') {
            return format!("*.{ext}");
        }
    }
    // Un mot court alphanumérique (ex: "zip", "pdf", "txt") filtre par extension *.zip
    if !trimmed.is_empty() && trimmed.len() <= 5 && trimmed.chars().all(|c| c.is_ascii_alphanumeric()) {
        return format!("*.{trimmed}");
    }
    format!("*{trimmed}*")
}

pub fn parse_rules(input: &str) -> Vec<FilterRule> {
    let mut rules = Vec::new();
    let mut current: Option<(RuleKind, bool, String, Vec<String>)> = None;

    let flush = |cur: Option<(RuleKind, bool, String, Vec<String>)>, rules: &mut Vec<FilterRule>| {
        if let Some((kind, persistent, prefix, tokens)) = cur {
            let pat = tokens.join(" ").trim().to_string();
            if !pat.is_empty() {
                rules.push(FilterRule {
                    kind,
                    pattern: normalize_pattern(&pat),
                    persistent,
                    raw_token: format!("{prefix}{pat}"),
                });
            }
        }
    };

    for raw_line in input.lines() {
        for token in raw_line.split_whitespace() {
            if let Some(rest) = token.strip_prefix("++") {
                flush(current.take(), &mut rules);
                let mut toks = Vec::new();
                if !rest.is_empty() { toks.push(rest.to_string()); }
                current = Some((RuleKind::Include, true, "++".into(), toks));
            } else if let Some(rest) = token.strip_prefix("--") {
                flush(current.take(), &mut rules);
                let mut toks = Vec::new();
                if !rest.is_empty() { toks.push(rest.to_string()); }
                current = Some((RuleKind::Exclude, true, "--".into(), toks));
            } else if let Some(rest) = token.strip_prefix('+') {
                flush(current.take(), &mut rules);
                let mut toks = Vec::new();
                if !rest.is_empty() { toks.push(rest.to_string()); }
                current = Some((RuleKind::Include, false, "+".into(), toks));
            } else if let Some(rest) = token.strip_prefix('-') {
                flush(current.take(), &mut rules);
                let mut toks = Vec::new();
                if !rest.is_empty() { toks.push(rest.to_string()); }
                current = Some((RuleKind::Exclude, false, "-".into(), toks));
            } else {
                if current.is_none() {
                    current = Some((RuleKind::Include, false, "+".into(), Vec::new()));
                }
                if let Some((_, _, _, ref mut toks)) = current {
                    toks.push(token.to_string());
                }
            }
        }
        flush(current.take(), &mut rules);
    }

    rules
}

/// Ne conserve que les règles persistantes (++ et --) lors d'un changement de répertoire
pub fn retain_persistent_filter(input: &str) -> String {
    parse_rules(input)
        .into_iter()
        .filter(|r| r.persistent)
        .map(|r| r.raw_token)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn visible_by_rules(name: &str, rules: &[FilterRule]) -> bool {
    if rules.is_empty() { return true; }

    let includes: Vec<&FilterRule> = rules.iter()
        .filter(|r| r.kind == RuleKind::Include).collect();
    let excluded = rules.iter()
        .filter(|r| r.kind == RuleKind::Exclude)
        .any(|r| wildcard_match(&r.pattern, name));

    if excluded { return false; }
    if includes.is_empty() { return true; }
    includes.iter().any(|r| wildcard_match(&r.pattern, name))
}

pub fn wildcard_match(pattern: &str, value: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let v: Vec<char> = value.to_lowercase().chars().collect();
    let (mut pi, mut vi) = (0usize, 0usize);
    let (mut star, mut retry) = (None, 0usize);

    while vi < v.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == v[vi]) {
            pi += 1;
            vi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            retry = vi;
        } else if let Some(star_pos) = star {
            pi = star_pos + 1;
            retry += 1;
            vi = retry;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' { pi += 1; }
    pi == p.len()
}
