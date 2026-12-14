//! Pantry coverage (#189, R-11, ADR-009): how many of a recipe's ingredients
//! the in-stock pantry covers. Pure and deterministic, so iPhone and Mac agree.
//!
//! The rule (spec D1, option B) starts from the CLI's matching: names are
//! lowercased, punctuation becomes space, and preparation words ("diced",
//! "to taste", …) are removed as whole words. An ingredient is covered by a
//! pantry item whose name equals it, or whose words appear as a contiguous
//! phrase inside it, or inside which its words appear ("olive oil" covers
//! "extra virgin olive oil"; "chicken thighs" covers "chicken"). When several
//! items match, an exact match beats a phrase, then the longer phrase wins,
//! then the smaller normalized name, then the smaller ID, so the input order
//! never matters. Optional ingredients are shown with their match but are not
//! counted. The percentage rounds down and is absent when nothing counts.

use uuid::Uuid;

/// One ingredient of the recipe, in recipe order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngredientRef {
    pub name: String,
    pub optional: bool,
}

/// One in-stock pantry item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PantryName {
    pub id: Uuid,
    pub name: String,
}

/// How one ingredient fares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngredientCoverage {
    pub name: String,
    pub optional: bool,
    pub matched: Option<PantryName>,
}

/// Coverage of one recipe by the pantry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    /// Non-optional ingredients.
    pub total: usize,
    /// Non-optional ingredients an in-stock item covers.
    pub covered: usize,
    /// `floor(covered × 100 / total)`; `None` when `total` is 0.
    pub percent: Option<u8>,
    pub ingredients: Vec<IngredientCoverage>,
}

/// Preparation words and phrases removed before matching, as whole words.
const PREP: &[&str] = &[
    "diced",
    "minced",
    "chopped",
    "sliced",
    "grated",
    "shredded",
    "crushed",
    "ground",
    "cubed",
    "halved",
    "quartered",
    "julienned",
    "peeled",
    "deveined",
    "trimmed",
    "pitted",
    "seeded",
    "cored",
    "melted",
    "softened",
    "frozen",
    "thawed",
    "dried",
    "fresh",
    "finely",
    "roughly",
    "thinly",
    "coarsely",
    "cut into strips",
    "cut into pieces",
    "cut into cubes",
    "to taste",
    "for garnish",
    "for serving",
    "large",
    "medium",
    "small",
    "whole",
];

/// Lowercase, punctuation to spaces, preparation words removed (whole words
/// only, longest phrases first), as words.
fn words(name: &str) -> Vec<String> {
    let lowered: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let mut words: Vec<String> = lowered.split_whitespace().map(str::to_owned).collect();
    let mut prep: Vec<Vec<&str>> = PREP.iter().map(|p| p.split(' ').collect()).collect();
    prep.sort_by_key(|p| std::cmp::Reverse(p.len()));
    for phrase in &prep {
        let mut i = 0;
        while i + phrase.len() <= words.len() {
            if words[i..i + phrase.len()]
                .iter()
                .zip(phrase)
                .all(|(w, p)| w == p)
            {
                words.drain(i..i + phrase.len());
            } else {
                i += 1;
            }
        }
    }
    words
}

/// Whether `phrase` occurs as contiguous words of `text`.
fn contains(text: &[String], phrase: &[String]) -> bool {
    !phrase.is_empty()
        && phrase.len() <= text.len()
        && text.windows(phrase.len()).any(|w| w == phrase)
}

/// How well an item matches: exact first, then phrase length in words.
/// `None` when it doesn't match.
fn strength(ingredient: &[String], item: &[String]) -> Option<(bool, usize)> {
    if ingredient.is_empty() || item.is_empty() {
        return None;
    }
    if ingredient == item {
        return Some((true, item.len()));
    }
    if contains(ingredient, item) {
        return Some((false, item.len()));
    }
    if contains(item, ingredient) {
        return Some((false, ingredient.len()));
    }
    None
}

/// Coverage of `ingredients` by the `in_stock` items (spec FR-006, D1-B).
pub fn coverage(ingredients: &[IngredientRef], in_stock: &[PantryName]) -> Coverage {
    let items: Vec<(Vec<String>, &PantryName)> =
        in_stock.iter().map(|p| (words(&p.name), p)).collect();
    let mut total = 0;
    let mut covered = 0;
    let rows = ingredients
        .iter()
        .map(|ing| {
            let want = words(&ing.name);
            let best = items
                .iter()
                .filter_map(|(w, p)| strength(&want, w).map(|s| (s, w, *p)))
                .max_by(|(sa, wa, pa), (sb, wb, pb)| {
                    sa.cmp(sb)
                        // The smaller name, then the smaller ID, wins.
                        .then_with(|| wb.cmp(wa))
                        .then_with(|| pb.id.cmp(&pa.id))
                })
                .map(|(_, _, p)| p.clone());
            if !ing.optional {
                total += 1;
                if best.is_some() {
                    covered += 1;
                }
            }
            IngredientCoverage {
                name: ing.name.clone(),
                optional: ing.optional,
                matched: best,
            }
        })
        .collect();
    let percent = (total > 0).then(|| u8::try_from(covered * 100 / total).unwrap_or(100));
    Coverage {
        total,
        covered,
        percent,
        ingredients: rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ing(name: &str) -> IngredientRef {
        IngredientRef {
            name: name.into(),
            optional: false,
        }
    }

    fn opt(name: &str) -> IngredientRef {
        IngredientRef {
            name: name.into(),
            optional: true,
        }
    }

    fn item(n: u128, name: &str) -> PantryName {
        PantryName {
            id: Uuid::from_u128(n),
            name: name.into(),
        }
    }

    fn matched(c: &Coverage) -> Vec<Option<&str>> {
        c.ingredients
            .iter()
            .map(|i| i.matched.as_ref().map(|p| p.name.as_str()))
            .collect()
    }

    #[test]
    fn exact_and_phrase_matches_in_both_directions() {
        let pantry = [
            item(1, "Olive Oil"),
            item(2, "chicken thighs"),
            item(3, "Salt"),
        ];
        let c = coverage(
            &[
                ing("extra-virgin olive oil"),
                ing("chicken"),
                ing("salt"),
                ing("saffron"),
            ],
            &pantry,
        );
        assert_eq!(
            matched(&c),
            [
                Some("Olive Oil"),
                Some("chicken thighs"),
                Some("Salt"),
                None
            ]
        );
        assert_eq!((c.total, c.covered, c.percent), (4, 3, Some(75)));
    }

    #[test]
    fn preparation_words_are_removed_as_whole_words_only() {
        let pantry = [item(1, "garlic"), item(2, "beef"), item(3, "groundnut oil")];
        let c = coverage(
            &[
                ing("Garlic, finely minced"),
                ing("ground beef"),
                ing("groundnut oil"),
                ing("black pepper, to taste"),
            ],
            &pantry,
        );
        // "groundnut" keeps its letters: the substring "ground" is not removed.
        assert_eq!(
            matched(&c),
            [Some("garlic"), Some("beef"), Some("groundnut oil"), None]
        );
        assert_eq!(words("black pepper, to taste"), ["black", "pepper"]);
        assert!(words("Large").is_empty());
    }

    #[test]
    fn the_strongest_match_wins_then_the_smaller_name_then_the_smaller_id() {
        // Exact beats phrase.
        let c = coverage(&[ing("olive oil")], &[item(1, "oil"), item(2, "olive oil")]);
        assert_eq!(matched(&c), [Some("olive oil")]);
        // A longer phrase beats a shorter one.
        let c = coverage(
            &[ing("extra virgin olive oil")],
            &[item(1, "oil"), item(2, "olive oil")],
        );
        assert_eq!(matched(&c), [Some("olive oil")]);
        // Equal strength: the smaller normalized name.
        let c = coverage(
            &[ing("chicken")],
            &[item(1, "chicken wings"), item(2, "chicken thighs")],
        );
        assert_eq!(matched(&c), [Some("chicken thighs")]);
        // Equal after normalization: the smaller ID.
        let c = coverage(
            &[ing("basil")],
            &[item(9, "Fresh basil"), item(4, "basil!")],
        );
        assert_eq!(
            c.ingredients[0].matched.as_ref().unwrap().id,
            Uuid::from_u128(4)
        );
    }

    #[test]
    fn the_result_does_not_depend_on_pantry_order() {
        let recipe = [ing("chicken"), ing("olive oil"), ing("basil"), opt("chili")];
        let mut pantry = vec![
            item(1, "chicken wings"),
            item(2, "chicken thighs"),
            item(3, "oil"),
            item(4, "olive oil"),
            item(5, "Fresh basil"),
            item(6, "basil"),
            item(7, "chili flakes"),
        ];
        let expected = coverage(&recipe, &pantry);
        for _ in 0..pantry.len() {
            pantry.rotate_left(1);
            assert_eq!(coverage(&recipe, &pantry), expected);
            pantry.reverse();
            assert_eq!(coverage(&recipe, &pantry), expected);
        }
    }

    #[test]
    fn optional_ingredients_are_shown_but_not_counted() {
        let c = coverage(
            &[ing("eggs"), opt("chives"), opt("parsley")],
            &[item(1, "eggs"), item(2, "chives")],
        );
        assert_eq!((c.total, c.covered, c.percent), (1, 1, Some(100)));
        assert_eq!(matched(&c), [Some("eggs"), Some("chives"), None]);
        assert!(c.ingredients[2].optional);
    }

    #[test]
    fn the_percentage_rounds_down_and_is_absent_when_nothing_counts() {
        let recipe: Vec<IngredientRef> = (0..9).map(|i| ing(&format!("thing{i}"))).collect();
        let pantry: Vec<PantryName> = (0..7).map(|i| item(i, &format!("thing{i}"))).collect();
        let c = coverage(&recipe, &pantry);
        assert_eq!((c.covered, c.total, c.percent), (7, 9, Some(77)));
        assert_eq!(coverage(&recipe[..3], &[]).percent, Some(0));
        assert_eq!(coverage(&[], &pantry).percent, None);
        assert_eq!(coverage(&[opt("chives")], &pantry).percent, None);
    }

    #[test]
    fn non_latin_and_accented_names_match() {
        let pantry = [
            item(1, "Miso blanco"),
            item(2, "味噌"),
            item(3, "Crème fraîche"),
        ];
        let c = coverage(&[ing("味噌"), ing("CRÈME FRAÎCHE"), ing("ψωμί")], &pantry);
        assert_eq!(matched(&c), [Some("味噌"), Some("Crème fraîche"), None]);
    }
}
