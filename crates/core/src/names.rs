//! Makes up names for towns, seas, mountains and the like.

use crate::demo::Rng;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Named {
    Kingdom,
    Town,
    Mountains,
    Forest,
    River,
    Sea,
}

const FIRST: &[&str] = &[
    "Ald", "Amber", "Ash", "Bel", "Brin", "Cael", "Cor", "Dun", "Eld", "Em", "Fal", "Fen", "Gar", "Hal", "Harrow", "Is", "Kal", "Kess", "Lor", "Mar", "Mor", "Nor", "Oster", "Pell", "Quen", "Rav",
    "Sel", "Sil", "Tarn", "Thal", "Thorn", "Ul", "Val", "Ves", "Wyn", "Yar",
];
const PLAIN: &[&str] = &["Black", "Bright", "Bitter", "Cold", "Crow", "Ember", "Frost", "Glimmer", "Gold", "Hollow", "Iron", "Moon", "Raven", "Red", "Silver", "Storm", "White", "Winter", "Wolf"];
const TOWN: &[&str] = &["bridge", "bury", "crest", "fell", "ford", "gate", "haven", "holm", "keep", "march", "mere", "mouth", "stead", "ton", "wick"];
const KINGDOM: &[&str] = &["ara", "aria", "dor", "enor", "eth", "heim", "ia", "mark", "moor", "oria", "wyn"];
const PEAKS: &[&str] = &["Mountains", "Peaks", "Range", "Spires", "Teeth", "Heights"];
const HARD: &[&str] = &["back", "crown", "fang", "horn", "spine", "stone"];
const WOODS: &[&str] = &["Forest", "Weald", "Wood", "Woods"];
const WATER: &[&str] = &["brook", "flow", "run", "wash", "water"];
const SEAS: &[&str] = &["Amber", "Bitter", "Endless", "Frozen", "Pale", "Quiet", "Restless", "Sapphire", "Shattered", "Silver", "Sunless", "Whispering"];

/// Gives each name once.
pub struct Names {
    rng: Rng,
    used: BTreeSet<String>,
}

impl Names {
    pub fn new(seed: u64) -> Names {
        Names { rng: Rng::new(seed.wrapping_mul(0x9e37_79b9).wrapping_add(77)), used: BTreeSet::new() }
    }

    /// Never gives this name.
    pub fn avoid(&mut self, name: &str) {
        self.used.insert(name.into());
    }

    fn pick(&mut self, from: &[&'static str]) -> &'static str {
        from[((self.rng.unit() * from.len() as f32) as usize).min(from.len() - 1)]
    }

    /// Two parts as one word, without three of the same letter or a clash such as "nn" in the middle of "Fennmere".
    fn joined(&mut self, first: &[&'static str], last: &[&'static str]) -> String {
        loop {
            let (a, b) = (self.pick(first), self.pick(last));
            if a.chars().last() != b.chars().next() && !a.to_lowercase().contains(b) {
                return format!("{a}{b}");
            }
        }
    }

    pub fn next(&mut self, what: Named) -> String {
        for _ in 0..200 {
            let either = self.rng.unit() < 0.5;
            let name = match what {
                Named::Kingdom => self.joined(FIRST, KINGDOM),
                Named::Town => self.joined(if either { FIRST } else { PLAIN }, TOWN),
                Named::Mountains if either => format!("{} {}", self.joined(PLAIN, HARD), self.pick(PEAKS)),
                Named::Mountains => format!("The {} {}", self.joined(FIRST, KINGDOM), self.pick(PEAKS)),
                Named::Forest if either => self.joined(PLAIN, &["wood", "shade", "weald", "thicket"]),
                Named::Forest => format!("{} {}", self.joined(FIRST, TOWN), self.pick(WOODS)),
                Named::River => self.joined(if either { FIRST } else { PLAIN }, WATER),
                Named::Sea if either => format!("The {} Sea", self.pick(SEAS)),
                Named::Sea => format!("Sea of {}", self.joined(FIRST, KINGDOM)),
            };
            if self.used.insert(name.clone()) {
                return name;
            }
        }
        // More names than there are ways to make them.
        (2..).map(|n| format!("{what:?} {n}")).find(|n| self.used.insert(n.clone())).expect("numbers don't run out")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_once_and_a_seed_repeats_them() {
        for what in [Named::Kingdom, Named::Town, Named::Mountains, Named::Forest, Named::River, Named::Sea] {
            let make = || {
                let mut n = Names::new(5);
                (0..60).map(|_| n.next(what)).collect::<Vec<_>>()
            };
            let names = make();
            assert_eq!(names, make());
            assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), 60);
        }
    }
}
