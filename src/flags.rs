use serde::Serialize;

/// A signal read from a listing's title and description
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ListingFlag {
    /// The seller wants to sell fast ("urgente", "preciso de vender", ...)
    Urgent,
    /// The item is unused ("nunca usado", "selado", "por estrear", ...)
    New,
    /// The item is used but in great condition ("como novo", "excelente estado", ...)
    #[serde(rename = "great_condition")]
    GreatCondition,
    /// The seller says the price is not up for discussion ("preço fixo", "não negociável", ...)
    #[serde(rename = "non_negotiable")]
    NonNegotiable,
}

impl ListingFlag {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Urgent => "URGENT",
            Self::New => "NEW",
            Self::GreatCondition => "GREAT",
            Self::NonNegotiable => "FIXED",
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Urgent => "urgent",
            Self::New => "new",
            Self::GreatCondition => "great_condition",
            Self::NonNegotiable => "non_negotiable",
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

/// Plain "bom estado" is left out on purpose: it is how sellers describe ordinary used items.
const GREAT_PHRASES: &[&str] = &[
    "como nov*",
    "quase nov*",
    "semi nov*",
    "seminov*",
    "estado nov*",
    "estado de nov*",
    "excelente estado",
    "excelentes estado",
    "otimo estado",
    "optimo estado",
    "muito bom estado",
    "perfeito estado",
    "estado perfeito",
    "impecavel",
    "impecaveis",
    "irrepreensivel",
    "like new",
    "as new",
    "mint condition",
    "excellent condition",
];

/// Bare "negociavel" is left out on purpose: "preço negociável" means the opposite. So is
/// "nao aceito trocas", which refuses trades, not lower offers.
const NON_NEGOTIABLE_PHRASES: &[&str] = &[
    "nao negociavel",
    "nao negociaveis",
    "nao e negociavel",
    "nao sao negociaveis",
    "prec* fix*",
    "preco firme",
    "sem negociacao",
    "sem negociacoes",
    "nao aceito propostas",
    "nao aceito ofertas",
    "nao aceito contrapropostas",
    "nao aceito contra propostas",
    "nao baixo",
    "nao faco desconto",
    "nao faco descontos",
    "non negotiable",
    "fixed price",
    "firm price",
];

const STEM_ENDINGS: &[&str] = &["o", "a", "os", "as"];

/// A match preceded by one of these within `NEGATION_WINDOW` words is ignored, for flags that
/// are `Negatable::Yes`
const NEGATIONS: &[&str] = &["nao", "not"];
const NEGATION_WINDOW: usize = 2;
/// Linking words skipped when counting the window, so "nao esta em excelente estado" is negated
const NEGATION_FILLERS: &[&str] = &["e", "esta", "estao", "em", "is", "in"];

/// Whether a negation in the words before a phrase cancels the match
#[derive(Clone, Copy, PartialEq, Eq)]
enum Negatable {
    Yes,
    /// The phrases are refusals themselves, often listed one after another with the punctuation
    /// lost ("nao troco, nao negociavel", "nao entrego, preco fixo"), so a "nao" before one
    /// usually ends the previous refusal rather than negating this one
    No,
}

const FLAG_PHRASES: &[(ListingFlag, &[&str], Negatable)] = &[
    (ListingFlag::Urgent, URGENT_PHRASES, Negatable::Yes),
    (ListingFlag::New, NEW_PHRASES, Negatable::Yes),
    (ListingFlag::GreatCondition, GREAT_PHRASES, Negatable::Yes),
    (ListingFlag::NonNegotiable, NON_NEGOTIABLE_PHRASES, Negatable::No),
];

/// Flags found in a listing's title and description, in a stable order (urgent, new, great, then
/// fixed). NEW wins over GREAT: an unused item is a stronger claim than one in great condition.
pub fn detect_flags(title: &str, description: Option<&str>) -> Vec<ListingFlag> {
    let mut text = title.to_string();
    if let Some(description) = description {
        text.push(' ');
        text.push_str(description);
    }
    let words = normalize(&text);

    let mut flags: Vec<ListingFlag> = FLAG_PHRASES
        .iter()
        .filter(|(_, phrases, negatable)| {
            phrases.iter().any(|phrase| contains_phrase(&words, phrase, *negatable))
        })
        .map(|(flag, _, _)| *flag)
        .collect();
    if flags.contains(&ListingFlag::New) {
        flags.retain(|flag| *flag != ListingFlag::GreatCondition);
    }
    flags
}

/// Whether `text` holds one of `phrases`, matched like the flag phrases and never negated
pub fn mentions_any(text: &str, phrases: &[&str]) -> bool {
    let words = normalize(text);
    phrases.iter().any(|phrase| contains_phrase(&words, phrase, Negatable::No))
}

/// Lowercase, accent-free words, with HTML tags removed
pub fn normalize(text: &str) -> Vec<String> {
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

/// Only the words before the phrase are checked for a negation, never the words inside it, so
/// a phrase may start with "nao" itself
fn contains_phrase(words: &[String], phrase: &str, negatable: Negatable) -> bool {
    let pattern: Vec<&str> = phrase.split(' ').collect();
    words.windows(pattern.len()).enumerate().any(|(start, window)| {
        window.iter().zip(&pattern).all(|(word, part)| word_matches(word, part))
            && !(negatable == Negatable::Yes && is_negated(words, start))
    })
}

fn word_matches(word: &str, part: &str) -> bool {
    part.strip_suffix('*').map_or(word == part, |stem| {
        word.strip_prefix(stem).is_some_and(|ending| STEM_ENDINGS.contains(&ending))
    })
}

fn is_negated(words: &[String], start: usize) -> bool {
    words[..start]
        .iter()
        .rev()
        .filter(|word| !NEGATION_FILLERS.contains(&word.as_str()))
        .take(NEGATION_WINDOW)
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
        let samples = ["como novo", "quase novo", "semi-novo", "seminovo", "estado novo"];
        let flagged: Vec<_> =
            samples.iter().filter(|s| flags_of(s).contains(&ListingFlag::New)).collect();
        assert!(flagged.is_empty(), "wrongly flagged new: {flagged:?}");
    }

    #[test]
    fn test_unrelated_words_have_no_flags() {
        let samples = ["novo preço", "nova geração", "usado", "selo", "seladora", "mint", "new"];
        let flagged: Vec<_> = samples.iter().filter(|s| !flags_of(s).is_empty()).collect();
        assert!(flagged.is_empty(), "wrongly flagged: {flagged:?}");
    }

    #[test]
    fn test_every_great_phrase_is_detected() {
        let samples = [
            "como novo",
            "televisão como nova",
            "jogos como novos",
            "quase novo",
            "semi-novo",
            "semi novas",
            "seminovo",
            "em estado novo",
            "em estado de nova",
            "excelente estado",
            "excelentes estado",
            "ótimo estado",
            "otimo estado",
            "óptimo estado",
            "muito bom estado",
            "perfeito estado",
            "estado perfeito",
            "estado impecável",
            "ecrãs impecáveis",
            "irrepreensível",
            "like new",
            "as new",
            "mint condition",
            "excellent condition",
        ];
        let missed: Vec<_> =
            samples.iter().filter(|s| flags_of(s) != vec![ListingFlag::GreatCondition]).collect();
        assert!(missed.is_empty(), "not flagged great: {missed:?}");
    }

    #[test]
    fn test_plain_good_condition_is_not_great() {
        let samples = ["bom estado", "em bom estado geral", "boa condição", "estado razoável"];
        let flagged: Vec<_> = samples.iter().filter(|s| !flags_of(s).is_empty()).collect();
        assert!(flagged.is_empty(), "wrongly flagged: {flagged:?}");
    }

    #[test]
    fn test_new_takes_precedence_over_great() {
        assert_eq!(flags_of("selado, como novo"), vec![ListingFlag::New]);
        assert_eq!(
            detect_flags("PS5 urgente", Some("Nunca usada, estado impecável")),
            vec![ListingFlag::Urgent, ListingFlag::New]
        );
    }

    #[test]
    fn test_great_combines_with_urgent() {
        assert_eq!(
            detect_flags("Bicicleta urgente", Some("em excelente estado")),
            vec![ListingFlag::Urgent, ListingFlag::GreatCondition]
        );
    }

    #[test]
    fn test_negated_phrases_are_ignored() {
        assert_eq!(flags_of("não está selado"), vec![]);
        assert_eq!(flags_of("nao e urgente"), vec![]);
        assert_eq!(flags_of("not sealed"), vec![]);
        assert_eq!(flags_of("não é como novo"), vec![]);
        assert_eq!(flags_of("not like new"), vec![]);
    }

    #[test]
    fn test_negation_skips_linking_words() {
        assert_eq!(flags_of("não está em excelente estado"), vec![]);
        assert_eq!(flags_of("nao estao em perfeito estado"), vec![]);
        assert_eq!(flags_of("is not in mint condition"), vec![]);
    }

    #[test]
    fn test_negation_only_reaches_two_words_back() {
        assert_eq!(flags_of("não tem caixa mas está selado"), vec![ListingFlag::New]);
        assert_eq!(flags_of("não tem riscos, impecável"), vec![ListingFlag::GreatCondition]);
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
    fn test_great_ignores_html_and_accents() {
        let description = "Consola<br />Estado: <b>IMPECÁVEL</b><br />Como-Nova";
        assert_eq!(detect_flags("PS5", Some(description)), vec![ListingFlag::GreatCondition]);
        assert_eq!(flags_of("ÓTIMO ESTADO"), vec![ListingFlag::GreatCondition]);
        assert_eq!(flags_of("impecavel"), vec![ListingFlag::GreatCondition]);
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
    fn test_every_non_negotiable_phrase_is_detected() {
        let samples = [
            "preço não negociável",
            "valores não negociáveis",
            "o preço não é negociável",
            "os preços não são negociáveis",
            "preço fixo",
            "preços fixos",
            "precos fixo",
            "preço firme",
            "sem negociação",
            "sem negociações",
            "não aceito propostas",
            "não aceito ofertas",
            "não aceito contrapropostas",
            "não aceito contra-propostas",
            "não baixo",
            "não faço desconto",
            "não faço descontos",
            "price is non negotiable",
            "non-negotiable",
            "fixed price",
            "firm price",
        ];
        let missed: Vec<_> =
            samples.iter().filter(|s| flags_of(s) != vec![ListingFlag::NonNegotiable]).collect();
        assert!(missed.is_empty(), "not flagged fixed: {missed:?}");
    }

    #[test]
    fn test_negotiable_and_trade_wording_is_not_fixed() {
        let samples = [
            "preço negociável",
            "valor negociável",
            "preço 90 negociável",
            "negociáveis",
            "não aceito trocas",
            "aceito propostas razoáveis",
            "faço desconto na compra de vários",
            "preço baixo",
            "painéis fixos",
        ];
        let flagged: Vec<_> = samples.iter().filter(|s| !flags_of(s).is_empty()).collect();
        assert!(flagged.is_empty(), "wrongly flagged: {flagged:?}");
    }

    #[test]
    fn test_a_negation_before_a_fixed_phrase_does_not_cancel_it() {
        assert_eq!(flags_of("não troco, não negociável"), vec![ListingFlag::NonNegotiable]);
        assert_eq!(flags_of("e não entrego. Preço fixo"), vec![ListingFlag::NonNegotiable]);
        assert_eq!(flags_of("não envio, não aceito propostas"), vec![ListingFlag::NonNegotiable]);
    }

    #[test]
    fn test_fixed_phrases_do_not_change_urgent_and_new_negation() {
        assert_eq!(flags_of("não é urgente, preço fixo"), vec![ListingFlag::NonNegotiable]);
        assert_eq!(flags_of("não está selado. Não negociável"), vec![ListingFlag::NonNegotiable]);
    }

    #[test]
    fn test_fixed_phrase_in_html_with_accents_and_case() {
        let description = "Consola PS5<br />\n<br />NÃO<br/>NEGOCIÁVEL!!! <b>Preço</b>-FIXO.";
        assert_eq!(detect_flags("PS5", Some(description)), vec![ListingFlag::NonNegotiable]);
    }

    #[test]
    fn test_all_flags_come_in_stable_order() {
        assert_eq!(
            detect_flags("Preço fixo", Some("nunca usado, venda urgente")),
            vec![ListingFlag::Urgent, ListingFlag::New, ListingFlag::NonNegotiable]
        );
    }

    #[test]
    fn test_flag_labels_and_serialization() {
        assert_eq!(ListingFlag::Urgent.label(), "URGENT");
        assert_eq!(ListingFlag::New.as_str(), "new");
        assert_eq!(ListingFlag::GreatCondition.label(), "GREAT");
        assert_eq!(ListingFlag::GreatCondition.as_str(), "great_condition");
        assert_eq!(ListingFlag::NonNegotiable.label(), "FIXED");
        assert_eq!(ListingFlag::NonNegotiable.as_str(), "non_negotiable");
        assert_eq!(
            serde_json::to_string(&[
                ListingFlag::Urgent,
                ListingFlag::New,
                ListingFlag::GreatCondition,
                ListingFlag::NonNegotiable
            ])
            .unwrap(),
            r#"["urgent","new","great_condition","non_negotiable"]"#
        );
    }
}
