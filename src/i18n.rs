//! English is the default. egui has no Arabic shaping or RTL, so both are done here.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Lang { #[default] En, Ar }

/// Shape and reorder a single line of Arabic text.
pub fn shape(s: &str) -> String {
    let shaped = ar_reshaper::reshape_line(s);
    let bidi = unicode_bidi::BidiInfo::new(&shaped, None);
    bidi.paragraphs.iter()
        .map(|p| bidi.reorder_line(p, p.range.clone()).into_owned())
        .collect()
}

impl Lang {
    pub fn t(self, en: &str, ar: &str) -> String {
        match self { Lang::En => en.to_string(), Lang::Ar => shape(ar) }
    }
    /// One entry per displayed line, so Arabic is never wrapped after reordering.
    pub fn consent(self) -> Vec<String> {
        match self {
            Lang::En => vec![
                "I confirm I am 18+ and agree that Launcherus provides games for free in".into(),
                "exchange for collecting my anonymized gameplay input telemetry (key".into(),
                "presses) AND low-resolution screenshots of the game window (336x336,".into(),
                "about 4 per second, only while the game is active), replacing my identity".into(),
                "with a rotating pseudonym, and licensing this dataset to AI companies.".into(),
            ],
            Lang::Ar => [
                "أقر بأن عمري 18 عاماً أو أكثر، وأوافق على أن Launcherus يقدم الألعاب مجاناً",
                "مقابل جمع بيانات مدخلات لعبي (ضغطات الأزرار) ولقطات شاشة منخفضة الدقة",
                "من نافذة اللعبة (336×336، بمعدل 4 إطارات تقريباً بالثانية، فقط أثناء اللعب)،",
                "واستبدال هويتي باسم مستعار متغير دورياً، وترخيص مجموعة البيانات هذه",
                "لشركات الذكاء الاصطناعي.",
            ].iter().map(|l| shape(l)).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn english_is_default() {
        assert_eq!(Lang::default(), Lang::En);
        assert_eq!(Lang::default().t("Store", "المتجر"), "Store");
    }
}
