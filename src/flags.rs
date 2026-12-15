use serde::Serialize;

/// A signal read from a listing's title and description
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ListingFlag {
    /// The seller wants to sell fast ("urgente", "preciso de vender", ...)
    Urgent,
    /// The item is unused ("nunca usado", "selado", "por estrear", ...)
    New,
}

impl ListingFlag {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Urgent => "URGENT",
            Self::New => "NEW",
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Urgent => "urgent",
            Self::New => "new",
        }
    }
}

/// Phrases are matched word by word on accent-folded, lowercased text.
/// A word ending in `*` is a stem that takes a Portuguese gender/number ending (o, a, os, as).
const URGENT_PHRASES: &[&str] = &[
    "urgente",
    "urgentes",
    "urgent",
    "urgencia",
    "preciso vender",
    "preciso de vender",
    "tenho de vender",
    "tenho que vender",
    "tem de sair",
    "tem que sair",
    "venda rapida",
    "saida rapida",
    "vendo rapido",
];

/// Bare "novo" is left out on purpose: "como novo", "quase novo" and "semi-novo" describe
/// used items, and "novo preco" or "nova geracao" are not about condition at all.
const NEW_PHRASES: &[&str] = &[
    "nunca usad*",
    "nunca foi usad*",
    "nunca utilizad*",
    "nunca foi utilizad*",
    "nunca abert*",
    "nunca foi abert*",
    "nunca estread*",
    "sem uso",
    "por estrear",
    "selad*",
    "lacrad*",
    "embalagem fechada",
    "embalagem original fechada",
    "brand new",
    "never used",
    "never been used",
    "never opened",
    "sealed",
    "unopened",
    "new in box",
];

const STEM_ENDINGS: &[&str] = &["o", "a", "os", "as"];

/// A match preceded by one of these within `NEGATION_WINDOW` words is ignored
const NEGATIONS: &[&str] = &["nao", "not"];
const NEGATION_WINDOW: usize = 2;

/// Flags found in a listing's title and description, in a stable order (urgent, then new)
pub fn detect_flags(title: &str, description: Option<&str>) -> Vec<ListingFlag> {
    let mut text = title.to_string();
    if let Some(description) = description {
        text.push(' ');
        text.push_str(description);
    }
    let words = normalize(&text);

    [(ListingFlag::Urgent, URGENT_PHRASES), (ListingFlag::New, NEW_PHRASES)]
        .into_iter()
        .filter(|(_, phrases)| phrases.iter().any(|phrase| contains_phrase(&words, phrase)))
        .map(|(flag, _)| flag)
        .collect()
}

/// Lowercase, accent-free words, with HTML tags removed
fn normalize(text: &str) -> Vec<String> {
    let mut cleaned = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                cleaned.push(' ');
            }
            _ if in_tag => {}
            _ => cleaned.extend(c.to_lowercase().map(fold_accent)),
        }
    }
    cleaned
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

const fn fold_accent(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        _ => c,
    }
}

fn contains_phrase(words: &[String], phrase: &str) -> bool {
    let pattern: Vec<&str> = phrase.split(' ').collect();
    words.windows(pattern.len()).enumerate().any(|(start, window)| {
        window.iter().zip(&pattern).all(|(word, part)| word_matches(word, part))
            && !is_negated(words, start)
    })
}

fn word_matches(word: &str, part: &str) -> bool {
    part.strip_suffix('*').map_or(word == part, |stem| {
        word.strip_prefix(stem).is_some_and(|ending| STEM_ENDINGS.contains(&ending))
    })
}

fn is_negated(words: &[String], start: usize) -> bool {
    words[start.saturating_sub(NEGATION_WINDOW)..start]
        .iter()
        .any(|word| NEGATIONS.contains(&word.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags_of(text: &str) -> Vec<ListingFlag> {
        detect_flags(text, None)
    }

    #[test]
    fn test_every_urgent_phrase_is_detected() {
        let samples = [
            "Vendo PS5 URGENTE",
            "motas urgentes",
            "urgent sale",
            "vendo com urgência",
            "preciso vender já",
            "preciso de vender até sexta",
            "tenho de vender",
            "tenho que vender",
            "tem de sair esta semana",
            "tem que sair",
            "venda rápida",
            "saída rápida",
            "vendo rápido",
        ];
        let missed: Vec<_> =
            samples.iter().filter(|s| flags_of(s) != vec![ListingFlag::Urgent]).collect();
        assert!(missed.is_empty(), "not flagged urgent: {missed:?}");
    }

    #[test]
    fn test_every_new_phrase_is_detected() {
        let samples = [
            "nunca usado",
            "telemóvel nunca usada",
            "nunca foi usado",
            "nunca utilizados",
            "nunca foi utilizada",
            "caixa nunca aberta",
            "nunca foi aberto",
            "sapatilhas nunca estreadas",
            "sem uso",
            "vestido por estrear",
            "jogo selado",
            "na caixa selada",
            "jogos selados",
            "produto lacrado",
            "embalagem fechada",
            "embalagem original fechada",
            "brand new",
            "never used",
            "never been used",
            "never opened",
            "factory sealed",
            "unopened box",
            "new in box",
        ];
        let missed: Vec<_> =
            samples.iter().filter(|s| flags_of(s) != vec![ListingFlag::New]).collect();
        assert!(missed.is_empty(), "not flagged new: {missed:?}");
    }

    #[test]
    fn test_used_condition_words_are_not_new() {
        let samples = [
            "como novo",
            "quase novo",
            "semi-novo",
            "seminovo",
            "estado novo",
            "novo preço",
            "nova geração",
            "usado",
            "selo",
            "seladora",
        ];
        let flagged: Vec<_> = samples.iter().filter(|s| !flags_of(s).is_empty()).collect();
        assert!(flagged.is_empty(), "wrongly flagged: {flagged:?}");
    }

    #[test]
    fn test_negated_phrases_are_ignored() {
        assert_eq!(flags_of("não está selado"), vec![]);
        assert_eq!(flags_of("nao e urgente"), vec![]);
        assert_eq!(flags_of("not sealed"), vec![]);
    }

    #[test]
    fn test_negation_only_reaches_two_words_back() {
        assert_eq!(flags_of("não tem caixa mas está selado"), vec![ListingFlag::New]);
    }

    #[test]
    fn test_html_and_punctuation_are_ignored() {
        let description = "Consola PS5<br />\n<br />\nNunca<br />usada!!! Venda-rápida.";
        assert_eq!(
            detect_flags("PS5", Some(description)),
            vec![ListingFlag::Urgent, ListingFlag::New]
        );
    }

    #[test]
    fn test_description_and_title_both_count() {
        assert_eq!(
            detect_flags("iPhone 14 urgente", Some("selado")),
            vec![ListingFlag::Urgent, ListingFlag::New]
        );
        assert_eq!(detect_flags("iPhone 14", Some("nunca usado")), vec![ListingFlag::New]);
        assert_eq!(detect_flags("iPhone 14", Some("bom estado")), vec![]);
    }

    #[test]
    fn test_empty_text_has_no_flags() {
        assert_eq!(detect_flags("", None), vec![]);
        assert_eq!(detect_flags("", Some("")), vec![]);
    }

    #[test]
    fn test_flag_labels_and_serialization() {
        assert_eq!(ListingFlag::Urgent.label(), "URGENT");
        assert_eq!(ListingFlag::New.as_str(), "new");
        assert_eq!(
            serde_json::to_string(&[ListingFlag::Urgent, ListingFlag::New]).unwrap(),
            r#"["urgent","new"]"#
        );
    }
}
