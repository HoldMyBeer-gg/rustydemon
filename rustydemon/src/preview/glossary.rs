//! Plain words for the names inside game files.
//!
//! A file says `EffectBonusCoefficient`; this says what that means.  Every
//! entry is filed under a topic (`wow.SpellEffect`), so a viewer for any
//! game can add its own and ask with the same call, and
//! [`crate::ui::hint`] shows the answer when the name is pointed at.

struct Topic {
    name: &'static str,
    /// The names to show first, most useful first.
    first: &'static [&'static str],
    /// A name, and what it means.
    words: &'static [(&'static str, &'static str)],
}

const TOPICS: &[Topic] = &[
    Topic {
        name: "wow.SpellEffect",
        first: &[
            "Effect",
            "EffectBasePointsF",
            "EffectBasePoints",
            "EffectBonusCoefficient",
            "BonusCoefficientFromAP",
            "EffectRealPointsPerLevel",
            "Variance",
            "EffectAura",
            "EffectAuraPeriod",
            "EffectIndex",
        ],
        words: &[
            ("SpellID", "The spell this is a part of."),
            (
                "Effect",
                "What this part of the spell does. The number is the game's own code for it.",
            ),
            (
                "EffectBasePointsF",
                "The amount: damage, healing, or a percentage, depending on what the effect is.",
            ),
            (
                "EffectBasePoints",
                "The amount: damage, healing, or a percentage, depending on what the effect is.",
            ),
            (
                "EffectBonusCoefficient",
                "How much of your spell power is added to damage, or of your healing power to a heal. 0.429 is 42.9%. It means nothing on an effect that does neither, which often says 1.",
            ),
            (
                "BonusCoefficientFromAP",
                "How much of your attack power is added to the amount. 0.1 is 10%.",
            ),
            (
                "EffectRealPointsPerLevel",
                "Added to the amount for each level past the spell's own, up to the spell's limit.",
            ),
            (
                "Variance",
                "How much the amount differs from one use to the next, as a share of it.",
            ),
            (
                "EffectAura",
                "What this part leaves on its target. 0 when it leaves nothing.",
            ),
            ("EffectAuraPeriod", "Time between ticks, in milliseconds."),
            (
                "EffectIndex",
                "Which part of the spell this is, counted from 0.",
            ),
            (
                "EffectChainTargets",
                "How many targets it can jump between.",
            ),
            ("EffectTriggerSpell", "Another spell this part sets off."),
            (
                "PvpMultiplier",
                "The amount is multiplied by this against other players.",
            ),
        ],
    },
    Topic {
        name: "wow.SpellPower",
        first: &["ManaCost", "PowerCostPct", "PowerType"],
        words: &[
            ("SpellID", "The spell this is the cost of."),
            (
                "ManaCost",
                "What the spell costs, in the kind of power PowerType names.",
            ),
            (
                "PowerCostPct",
                "What the spell costs as a percentage of base mana.",
            ),
            ("PowerType", "The kind of power the spell uses. 0 is mana."),
        ],
    },
];

fn topic(name: &str) -> Option<&'static Topic> {
    TOPICS.iter().find(|t| t.name == name)
}

/// What `word` means under `topic`.
pub fn explain(topic_name: &str, word: &str) -> Option<&'static str> {
    let topic = topic(topic_name)?;
    Some(topic.words.iter().find(|(w, _)| *w == word)?.1)
}

/// Where `word` belongs among the names of its topic: a low number is near
/// the front, `None` is wherever the file had it.
pub fn place(topic_name: &str, word: &str) -> Option<usize> {
    topic(topic_name)?.first.iter().position(|w| *w == word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_explained_under_its_own_topic_only() {
        let text = explain("wow.SpellEffect", "EffectBonusCoefficient").unwrap();
        assert!(text.contains("spell power"), "{text}");
        assert_eq!(explain("wow.SpellPower", "EffectBonusCoefficient"), None);
        assert_eq!(explain("wow.SpellEffect", "Nonsense"), None);
        assert_eq!(explain("nowhere", "ManaCost"), None);
    }

    #[test]
    fn no_topic_or_word_is_there_twice() {
        assert!(!TOPICS.is_empty());
        for (i, t) in TOPICS.iter().enumerate() {
            assert!(TOPICS[..i].iter().all(|o| o.name != t.name), "{}", t.name);
            for (k, (w, text)) in t.words.iter().enumerate() {
                assert!(t.words[..k].iter().all(|(o, _)| o != w), "{w}");
                assert!(text.ends_with('.'), "{w}");
            }
        }
    }
}
