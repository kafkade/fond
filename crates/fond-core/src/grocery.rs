//! Grocery list rules (#190, R-12): which store aisle an item belongs to, and
//! how stored items group into the lines the owner sees. Pure and
//! deterministic, so iPhone and Mac agree.
//!
//! **Aisles** (spec FR-002). A name is matched against a table of words and
//! phrases, whole words only and ignoring plurals. The longest phrase wins;
//! between equally long ones the rightmost does, because in English the last
//! noun names the thing ("rice vinegar" is a vinegar, "chicken stock" a stock).
//! Text after a comma or parenthesis counts only when nothing before it
//! matches. Names nothing matches are in [`Aisle::Other`].
//!
//! **Lines** (spec D2, option A). Items with the same normalized name and the
//! same checked state share a line. Quantities are added only when every one is
//! an exact number and the units are equal; the sum is exact, never rounded.
//! Anything else is listed side by side. No unit is ever converted.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use uuid::Uuid;

use crate::name::normalized_name;

/// A store aisle, in shop order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Aisle {
    Produce,
    MeatSeafood,
    DairyEggs,
    Bakery,
    GrainsPasta,
    Canned,
    OilsVinegars,
    Spices,
    Condiments,
    Baking,
    Frozen,
    Beverages,
    Other,
}

impl Aisle {
    /// Every aisle, in shop order.
    pub const ALL: [Self; 13] = [
        Self::Produce,
        Self::MeatSeafood,
        Self::DairyEggs,
        Self::Bakery,
        Self::GrainsPasta,
        Self::Canned,
        Self::OilsVinegars,
        Self::Spices,
        Self::Condiments,
        Self::Baking,
        Self::Frozen,
        Self::Beverages,
        Self::Other,
    ];

    /// The stable key stored in a grocery item's `aisle` field.
    pub fn key(self) -> &'static str {
        match self {
            Self::Produce => "produce",
            Self::MeatSeafood => "meat_seafood",
            Self::DairyEggs => "dairy_eggs",
            Self::Bakery => "bakery",
            Self::GrainsPasta => "grains_pasta",
            Self::Canned => "canned",
            Self::OilsVinegars => "oils_vinegars",
            Self::Spices => "spices",
            Self::Condiments => "condiments",
            Self::Baking => "baking",
            Self::Frozen => "frozen",
            Self::Beverages => "beverages",
            Self::Other => "other",
        }
    }

    /// The aisle with this key, or `None` for text this build doesn't know.
    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.key() == key)
    }

    /// Where a stored `aisle` value is shown: unknown or missing is
    /// [`Aisle::Other`].
    pub fn from_key(key: Option<&str>) -> Self {
        key.and_then(Self::parse).unwrap_or(Self::Other)
    }
}

/// Words and phrases per aisle, comma separated.
const TABLE: &[(Aisle, &str)] = &[
    (
        Aisle::Produce,
        "apple, apricot, artichoke, arugula, asparagus, avocado, banana, bean sprout, beet, bell pepper, \
         bell peppers, berry, blackberry, blueberry, bok choy, broccoli, broccolini, brussels sprout, \
         butternut squash, cabbage, cantaloupe, carrot, cauliflower, celery, chard, cherry, cherry tomato, \
         chili pepper, chili peppers, chive, cilantro, clove garlic, collard, corn, corn on the cob, \
         cranberry, cucumber, daikon, eggplant, endive, fennel bulb, fig, garlic, garlic clove, ginger, \
         grape, grapefruit, green bean, green onion, green pepper, green peppers, habanero, head of garlic, \
         herb, jalapeno, jalapeño, kale, kiwi, leek, lemon, lemon juice, lemon zest, lemongrass, lettuce, \
         lime, lime juice, lime zest, mango, melon, mint, mushroom, nectarine, okra, onion, orange, \
         orange zest, papaya, parsley, parsnip, pea, peach, pear, peppers, pineapple, plum, pomegranate, \
         potato, pumpkin, radicchio, radish, raspberry, red pepper, red peppers, rhubarb, romaine, rutabaga, \
         basil, dill, salad, scallion, serrano, shallot, snap pea, snow pea, spinach, spring onion, sprout, \
         squash, strawberry, sweet potato, thai basil, tofu, tomatillo, tomato, turnip, watercress, \
         watermelon, yam, yellow pepper, yellow peppers, yuca, zucchini",
    ),
    (
        Aisle::MeatSeafood,
        "anchovy, bacon, beef, brisket, catfish, chicken, chicken breast, chicken thigh, chicken wing, \
         chorizo, clam, cod, crab, duck, fish, fish fillet, halibut, ham, lamb, lobster, meat, meatball, \
         mussel, octopus, oyster, pancetta, pepperoni, pork, prosciutto, rib, salami, salmon, sausage, \
         scallop, shrimp, prawn, sirloin, squid, steak, tilapia, trout, tuna steak, turkey, veal",
    ),
    (
        Aisle::DairyEggs,
        "almond milk, brie, butter, buttermilk, cheddar, cheese, cream, cream cheese, creme fraiche, \
         crème fraîche, curd, egg, egg white, egg yolk, feta, ghee, goat cheese, gouda, gruyere, gruyère, \
         half and half, heavy cream, kefir, margarine, mascarpone, milk, mozzarella, oat milk, paneer, \
         parmesan, parmigiano, pecorino, provolone, ricotta, sour cream, soy milk, whipping cream, yogurt, \
         yoghurt",
    ),
    (
        Aisle::Bakery,
        "bagel, baguette, bread, breadcrumb, bread crumb, brioche, bun, ciabatta, croissant, english muffin, \
         focaccia, muffin, naan, panko, pita, roll, sourdough, toast, tortilla",
    ),
    (
        Aisle::GrainsPasta,
        "barley, bulgur, cereal, couscous, farro, fettuccine, fusilli, granola, lasagna, linguine, macaroni, \
         millet, noodle, oat, oatmeal, orzo, pasta, penne, polenta, quinoa, ramen, rice, rice paper, \
         rigatoni, soba, spaghetti, udon, vermicelli",
    ),
    (
        Aisle::Canned,
        "artichoke heart, bean, black bean, bouillon, broth, cannellini bean, canned, caper, chickpea, \
         chipotle in adobo, coconut cream, coconut milk, condensed milk, crushed tomato, diced tomato, \
         evaporated milk, garbanzo bean, kidney bean, lentil, olive, passata, pickle, pinto bean, \
         roasted red pepper, roasted red peppers, soup, split pea, stock, sun dried tomato, tomato paste, \
         tomato puree, tomato sauce, tuna, water chestnut, white bean",
    ),
    (Aisle::OilsVinegars, "cooking spray, oil, vinegar"),
    (
        Aisle::Spices,
        "allspice, anise, bay leaf, bay leaves, black pepper, cardamom, cayenne, cayenne pepper, \
         chile powder, chili, chili flake, chili powder, cinnamon, clove, coriander, coriander seed, cumin, \
         curry leaf, curry leaves, curry powder, fennel, fennel seed, fenugreek, five spice, garam masala, \
         garlic powder, italian seasoning, marjoram, mustard powder, mustard seed, nutmeg, onion powder, \
         oregano, paprika, pepper, peppercorn, poppy seed, red pepper flake, rosemary, rub, saffron, sage, \
         salt, seasoning, sesame seed, spice, star anise, sumac, szechuan peppercorn, tarragon, thyme, \
         turmeric, white pepper, za'atar, zaatar",
    ),
    (
        Aisle::Condiments,
        "aioli, almond butter, bbq sauce, chutney, curry paste, dressing, gochujang, harissa, hoisin, \
         horseradish, hot sauce, hummus, jam, jelly, ketchup, kimchi, mayo, mayonnaise, mirin, miso, mustard, \
         nut butter, peanut butter, pesto, relish, salsa, sambal, sauce, sauerkraut, sriracha, tahini, \
         tamari, tamarind, vinaigrette, wasabi, worcestershire",
    ),
    (
        Aisle::Baking,
        "agave, almond, almond extract, almond flour, baking powder, baking soda, cashew, chocolate, \
         chocolate chip, cocoa, cocoa powder, coconut, coconut sugar, corn syrup, cornmeal, cornstarch, \
         corn starch, date, extract, flour, food coloring, gelatin, hazelnut, honey, icing, maple syrup, \
         marshmallow, molasses, nut, peanut, pecan, pine nut, pistachio, raisin, shortening, sprinkle, sugar, \
         syrup, vanilla, vanilla bean, walnut, yeast",
    ),
    (
        Aisle::Frozen,
        "frozen, gelato, ice, ice cream, phyllo, filo, pie crust, puff pastry, sorbet",
    ),
    (
        Aisle::Beverages,
        "beer, champagne, cider, coffee, cola, espresso, juice, kombucha, lemonade, rum, sake, sherry, soda, \
         tea, tequila, vodka, water, whiskey, wine",
    ),
];

/// Herbs and roots sold both fresh and dried: "fresh thyme" is produce,
/// "dried basil" and "ground ginger" are spices.
const FRESH_OR_DRIED: &str = "basil, chive, cilantro, coriander, dill, ginger, marjoram, mint, oregano, \
                              parsley, rosemary, sage, tarragon, thyme, turmeric";

/// A word without its English plural ending. Only has to be consistent: the
/// table's words go through it too.
fn singular(word: &str) -> String {
    // "peppers" are vegetables; "pepper" is a spice.
    if word == "peppers" {
        return word.to_owned();
    }
    if let Some(stem) = word.strip_suffix("ies")
        && stem.chars().count() > 1
    {
        return format!("{stem}y");
    }
    for ending in ["oes", "shes", "ches", "xes"] {
        if word.ends_with(ending) {
            return word[..word.len() - 2].to_owned();
        }
    }
    match word.strip_suffix('s') {
        Some(stem) if stem.chars().count() > 2 && !stem.ends_with(['s', 'u']) => stem.to_owned(),
        _ => word.to_owned(),
    }
}

/// Lowercase singular words; punctuation other than an inner apostrophe
/// separates.
fn words(text: &str) -> Vec<String> {
    normalized_name(text)
        .replace('’', "'")
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && !is_mark(c))
        .map(|w| w.trim_matches('\''))
        .filter(|w| !w.is_empty())
        .map(singular)
        .collect()
}

/// A combining accent, part of the letter before it.
fn is_mark(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

/// [`TABLE`] with every phrase as words.
static PHRASES: LazyLock<Vec<(Vec<String>, Aisle)>> = LazyLock::new(|| {
    TABLE
        .iter()
        .flat_map(|(aisle, phrases)| phrases.split(", ").map(|p| (words(p), *aisle)))
        .collect()
});

/// The table entry that best matches `name`'s words.
fn place(name: &[String]) -> Option<Aisle> {
    let mut best: Option<((usize, usize), Aisle)> = None;
    for (phrase, aisle) in PHRASES.iter() {
        for (at, window) in name.windows(phrase.len()).enumerate() {
            let score = (phrase.len(), at + phrase.len());
            if window == phrase && best.is_none_or(|(b, _)| score > b) {
                best = Some((score, *aisle));
            }
        }
    }
    let (_, aisle) = best?;
    let has = |w: &str| name.iter().any(|n| n == w);
    if FRESH_OR_DRIED.split(", ").any(has) && matches!(aisle, Aisle::Produce | Aisle::Spices) {
        if has("fresh") {
            return Some(Aisle::Produce);
        }
        if has("dried") || has("ground") || has("powder") {
            return Some(Aisle::Spices);
        }
    }
    Some(aisle)
}

/// The aisle a new item named `name` goes in.
pub fn aisle_for(name: &str) -> Aisle {
    let all = words(name);
    // Said outright, wherever it is in the name.
    if all.iter().any(|w| w == "frozen") {
        return Aisle::Frozen;
    }
    if all.iter().any(|w| w == "canned") {
        return Aisle::Canned;
    }
    let head = name.split([',', '(']).next().unwrap_or("");
    place(&words(head))
        .or_else(|| place(&all))
        .unwrap_or(Aisle::Other)
}

/// One stored grocery item, as the grouping rule reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemRef {
    pub id: Uuid,
    pub name: String,
    pub checked: bool,
    pub qty: Option<String>,
    pub unit: Option<String>,
    /// The stored aisle key.
    pub aisle: Option<String>,
    pub recipe: Option<Uuid>,
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// As written on the line's first (smallest-ID) item.
    pub name: String,
    pub checked: bool,
    /// The first item's aisle.
    pub aisle: Aisle,
    /// The exact sum, or each quantity side by side; `None` when no item has
    /// one.
    pub quantity: Option<String>,
    /// The line's items, by ID.
    pub items: Vec<Uuid>,
    /// The distinct recipes they came from, by ID.
    pub recipes: Vec<Uuid>,
}

/// Group items into lines: unchecked lines first, then by aisle in shop order,
/// then by normalized name. The input order never matters.
pub fn lines(items: &[ItemRef]) -> Vec<Line> {
    let mut groups: BTreeMap<(String, bool), Vec<&ItemRef>> = BTreeMap::new();
    for item in items {
        groups
            .entry((normalized_name(&item.name), item.checked))
            .or_default()
            .push(item);
    }
    let mut lines: Vec<(String, Line)> = groups
        .into_iter()
        .filter_map(|((name, checked), mut group)| {
            group.sort_by_key(|i| i.id);
            let first = group.first()?;
            let mut recipes: Vec<Uuid> = group.iter().filter_map(|i| i.recipe).collect();
            recipes.sort_unstable();
            recipes.dedup();
            let line = Line {
                name: first.name.clone(),
                checked,
                aisle: Aisle::from_key(first.aisle.as_deref()),
                quantity: combined(&group),
                items: group.iter().map(|i| i.id).collect(),
                recipes,
            };
            Some((name, line))
        })
        .collect();
    lines.sort_by(|(na, a), (nb, b)| {
        (a.checked, a.aisle, na.as_str()).cmp(&(b.checked, b.aisle, nb.as_str()))
    });
    lines.into_iter().map(|(_, line)| line).collect()
}

fn text(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn combined(group: &[&ItemRef]) -> Option<String> {
    let shown: Vec<String> = group
        .iter()
        .filter_map(|i| {
            let parts: Vec<&str> = [text(i.qty.as_deref()), text(i.unit.as_deref())]
                .into_iter()
                .flatten()
                .collect();
            (!parts.is_empty()).then(|| parts.join(" "))
        })
        .collect();
    if shown.len() > 1
        && let Some(sum) = exact_sum(group)
    {
        return Some(sum);
    }
    (!shown.is_empty()).then(|| shown.join(" · "))
}

/// The sum with its unit, when every item has an exact number and the units
/// are equal.
fn exact_sum(group: &[&ItemRef]) -> Option<String> {
    let unit = text(group.first()?.unit.as_deref());
    let same =
        |other: Option<&str>| text(other).map(str::to_lowercase) == unit.map(str::to_lowercase);
    let mut total = Number::ZERO;
    for item in group {
        if !same(item.unit.as_deref()) {
            return None;
        }
        total = total.plus(Number::parse(text(item.qty.as_deref())?)?)?;
    }
    let total = total.to_string();
    Some(match unit {
        Some(unit) => format!("{total} {unit}"),
        None => total,
    })
}

/// An exact non-negative rational, and whether to write it as a decimal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Number {
    num: u64,
    den: u64,
    decimal: bool,
}

const FRACTIONS: &[(char, u64, u64)] = &[
    ('½', 1, 2),
    ('⅓', 1, 3),
    ('⅔', 2, 3),
    ('¼', 1, 4),
    ('¾', 3, 4),
    ('⅕', 1, 5),
    ('⅖', 2, 5),
    ('⅗', 3, 5),
    ('⅘', 4, 5),
    ('⅙', 1, 6),
    ('⅚', 5, 6),
    ('⅛', 1, 8),
    ('⅜', 3, 8),
    ('⅝', 5, 8),
    ('⅞', 7, 8),
];

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn digits(s: &str) -> Option<u64> {
    let ok = (1..=9).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    if ok { s.parse().ok() } else { None }
}

impl Number {
    const ZERO: Self = Self {
        num: 0,
        den: 1,
        decimal: false,
    };

    fn new(num: u64, den: u64, decimal: bool) -> Option<Self> {
        if den == 0 {
            return None;
        }
        let g = gcd(num, den);
        Some(Self {
            num: num / g,
            den: den / g,
            decimal,
        })
    }

    fn plus(self, other: Self) -> Option<Self> {
        let g = gcd(self.den, other.den);
        let den = self.den.checked_mul(other.den / g)?;
        let num = self
            .num
            .checked_mul(other.den / g)?
            .checked_add(other.num.checked_mul(self.den / g)?)?;
        Self::new(num, den, self.decimal || other.decimal)
    }

    /// `2`, `1.5`, `1,5`, `1/2`, `1 1/2`, `½`, `1½`, `1 ½`. Ranges,
    /// approximations, words, and `1,000` (a thousand or one?) are not exact.
    fn parse(s: &str) -> Option<Self> {
        if let Some(n) = digits(s) {
            return Self::new(n, 1, false);
        }
        if let Some((whole, part)) = s.split_once(['.', ',']) {
            if part.len() > 6 || (s.contains(',') && part.len() == 3) {
                return None;
            }
            let whole = if whole.is_empty() { 0 } else { digits(whole)? };
            let scale = 10u64.pow(u32::try_from(part.len()).ok()?);
            let num = whole.checked_mul(scale)?.checked_add(digits(part)?)?;
            return Self::new(num, scale, true);
        }
        let last = s.chars().last()?;
        if let Some((c, num, den)) = FRACTIONS.iter().find(|(c, _, _)| *c == last) {
            let whole = s.strip_suffix(*c)?.trim_end();
            let whole = if whole.is_empty() { 0 } else { digits(whole)? };
            return Self::new(whole, 1, false)?.plus(Self::new(*num, *den, false)?);
        }
        let (top, den) = s.split_once('/')?;
        let den = digits(den.trim_start())?;
        let top = top.trim_end();
        match top.split_once(' ') {
            Some((whole, num)) => Self::new(digits(whole)?, 1, false)?.plus(Self::new(
                digits(num.trim_start())?,
                den,
                false,
            )?),
            None => Self::new(digits(top)?, den, false),
        }
    }

    /// As an exact decimal, when it has one.
    fn as_decimal(self) -> Option<String> {
        let mut scale: u64 = 1;
        while !scale.is_multiple_of(self.den) {
            scale = scale.checked_mul(10).filter(|s| *s <= 1_000_000)?;
        }
        let places = scale.ilog10() as usize;
        let scaled = self.num.checked_mul(scale / self.den)?;
        Some(format!("{}.{:0places$}", scaled / scale, scaled % scale,))
    }
}

impl std::fmt::Display for Number {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.den == 1 {
            return write!(f, "{}", self.num);
        }
        if self.decimal
            && let Some(text) = self.as_decimal()
        {
            return f.write_str(&text);
        }
        let (whole, rest) = (self.num / self.den, self.num % self.den);
        if whole == 0 {
            write!(f, "{rest}/{}", self.den)
        } else {
            write!(f, "{whole} {rest}/{}", self.den)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // FR-002, SC-004

    #[test]
    fn names_go_to_the_expected_aisle() {
        let table: &[(Aisle, &[&str])] = &[
            (
                Aisle::Produce,
                &[
                    "Onions",
                    "2 lemons",
                    "garlic cloves",
                    "Sweet potatoes",
                    "red bell pepper",
                    "Peppers",
                    "fresh thyme",
                    "cilantro",
                    "ginger",
                    "butter lettuce",
                    "Cherry tomatoes, halved",
                    "raspberries",
                    "eggplant",
                    "jalapeño",
                    "lemon juice",
                ],
            ),
            (
                Aisle::MeatSeafood,
                &[
                    "chicken thighs (boneless)",
                    "ground beef",
                    "Bacon",
                    "salmon fillets",
                ],
            ),
            (
                Aisle::DairyEggs,
                &[
                    "Milk",
                    "eggs",
                    "unsalted butter",
                    "sour cream",
                    "crème fraîche",
                    "Parmesan cheese",
                ],
            ),
            (
                Aisle::Bakery,
                &["sourdough bread", "corn tortillas", "hamburger buns"],
            ),
            (
                Aisle::GrainsPasta,
                &["jasmine rice", "egg noodles", "rolled oats"],
            ),
            (
                Aisle::Canned,
                &[
                    "chicken broth",
                    "coconut milk",
                    "vegetable stock",
                    "tomato paste",
                    "black beans",
                    "canned corn",
                    "corn, canned",
                    "olives",
                ],
            ),
            (
                Aisle::OilsVinegars,
                &["extra-virgin olive oil", "rice vinegar", "vegetable oil"],
            ),
            (
                Aisle::Spices,
                &[
                    "kosher salt",
                    "black pepper",
                    "bay leaves",
                    "dried basil",
                    "ground ginger",
                    "garlic powder",
                    "whole cloves",
                    "thyme",
                    "Za’atar",
                    "red pepper flakes",
                ],
            ),
            (
                Aisle::Condiments,
                &["fish sauce", "soy sauce", "Peanut butter", "Dijon mustard"],
            ),
            (
                Aisle::Baking,
                &[
                    "bread flour",
                    "brown sugar",
                    "vanilla extract",
                    "baking soda",
                    "chocolate chips",
                ],
            ),
            (
                Aisle::Frozen,
                &[
                    "frozen peas",
                    "peas, frozen",
                    "vanilla ice cream",
                    "puff pastry",
                ],
            ),
            (
                Aisle::Beverages,
                &["orange juice", "dry white wine", "coffee"],
            ),
            // Whole words only: no "ham" in "graham", no "oil" in "foil".
            (
                Aisle::Other,
                &[
                    "味噌",
                    "Ψωμί",
                    "aluminum foil",
                    "graham",
                    "paper towels",
                    "",
                    "  ,",
                ],
            ),
        ];
        let mut wrong = Vec::new();
        for (aisle, names) in table {
            for name in *names {
                let got = aisle_for(name);
                if got != *aisle {
                    wrong.push(format!("{name:?}: {got:?}, expected {aisle:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_phrase_is_in_one_aisle_only() {
        let mut seen: BTreeMap<Vec<String>, Aisle> = BTreeMap::new();
        for (aisle, phrases) in TABLE {
            for phrase in phrases.split(", ") {
                let key = words(phrase);
                assert!(!key.is_empty(), "{phrase:?}");
                if let Some(other) = seen.insert(key, *aisle) {
                    assert_eq!(other, *aisle, "{phrase:?} is in two aisles");
                }
            }
        }
    }

    #[test]
    fn aisle_keys_round_trip_and_unknown_text_is_other() {
        for aisle in Aisle::ALL {
            assert_eq!(Aisle::parse(aisle.key()), Some(aisle));
        }
        for unknown in [None, Some(""), Some("Produce"), Some("cheese counter")] {
            assert_eq!(Aisle::from_key(unknown), Aisle::Other);
        }
        assert!(Aisle::ALL.is_sorted());
    }

    // FR-003, FR-006, SC-005

    fn item(n: u128, name: &str, qty: &str, unit: &str) -> ItemRef {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        ItemRef {
            id: Uuid::from_u128(n),
            name: name.into(),
            checked: false,
            qty: some(qty),
            unit: some(unit),
            aisle: Some(aisle_for(name).key().into()),
            recipe: None,
        }
    }

    fn quantity(parts: &[(&str, &str)]) -> Option<String> {
        let items: Vec<ItemRef> = (1..)
            .zip(parts)
            .map(|(n, (q, u))| item(n, "thing", q, u))
            .collect();
        let lines = lines(&items);
        assert_eq!(lines.len(), 1);
        lines[0].quantity.clone()
    }

    #[test]
    fn exact_quantities_in_one_unit_are_added_exactly() {
        for (parts, sum) in [
            (&[("1", ""), ("½", "")][..], "1 1/2"),
            (&[("1/3", "cup"), ("1/3", "cup"), ("1/3", "cup")], "1 cup"),
            (
                &[("1 1/2", "cups"), ("1½", "Cups "), ("1 ½", "cups")],
                "4 1/2 cups",
            ),
            (&[("1/5", ""), ("1/5", "")], "2/5"),
            (&[("200", "g"), ("50", "g")], "250 g"),
            // Exact, not the nearest kitchen fraction (1 1/3).
            (&[("1.1", "kg"), ("0.25", "kg")], "1.35 kg"),
            (&[("1,5", "l"), (".5", "l")], "2 l"),
            (&[("1.05", "l"), ("2", "l")], "3.05 l"),
            (&[("0.5", "cup"), ("1/3", "cup")], "5/6 cup"),
        ] {
            assert_eq!(quantity(parts).as_deref(), Some(sum), "{parts:?}");
        }
    }

    #[test]
    fn anything_inexact_is_listed_side_by_side_as_typed() {
        for (parts, shown) in [
            (&[("200", "g"), ("1", "stick")][..], "200 g · 1 stick"),
            (&[("1", ""), ("200", "g")], "1 · 200 g"),
            (&[("2-3", ""), ("1", "")], "2-3 · 1"),
            (&[("about 1", "cup"), ("1", "cup")], "about 1 cup · 1 cup"),
            (&[("a handful", ""), ("1", "")], "a handful · 1"),
            (&[("1,000", "g"), ("1", "g")], "1,000 g · 1 g"),
            (&[("1/0", ""), ("1", "")], "1/0 · 1"),
            (&[("1", ""), ("-1", "")], "1 · -1"),
            (&[("", "pinch"), ("1", "pinch")], "pinch · 1 pinch"),
            (&[("99999999999", "g"), ("1", "g")], "99999999999 g · 1 g"),
        ] {
            assert_eq!(quantity(parts).as_deref(), Some(shown), "{parts:?}");
        }
        // One quantity is never rewritten; items without one add nothing.
        assert_eq!(
            quantity(&[("1.50", "l"), ("", "")]).as_deref(),
            Some("1.50 l")
        );
        assert_eq!(quantity(&[("", ""), (" ", "")]), None);
    }

    #[test]
    fn items_group_by_name_and_checked_state_in_shop_order() {
        let (r1, r2) = (Uuid::from_u128(71), Uuid::from_u128(72));
        let mut items = vec![
            ItemRef {
                recipe: Some(r2),
                ..item(1, "Onion", "1", "")
            },
            ItemRef {
                recipe: Some(r1),
                aisle: Some("other".into()),
                ..item(2, " onion ", "½", "")
            },
            item(3, "onion", "", ""),
            ItemRef {
                checked: true,
                ..item(4, "onion", "3", "")
            },
            item(5, "Coffee", "", ""),
            item(6, "apples", "", ""),
            ItemRef {
                checked: true,
                ..item(7, "Milk", "", "")
            },
            ItemRef {
                aisle: Some("cheese counter".into()),
                ..item(8, "Brie", "", "")
            },
        ];
        let expected = lines(&items);
        let summary: Vec<(&str, bool, Aisle)> = expected
            .iter()
            .map(|l| (l.name.as_str(), l.checked, l.aisle))
            .collect();
        assert_eq!(
            summary,
            [
                ("apples", false, Aisle::Produce),
                ("Onion", false, Aisle::Produce),
                ("Coffee", false, Aisle::Beverages),
                ("Brie", false, Aisle::Other),
                ("onion", true, Aisle::Produce),
                ("Milk", true, Aisle::DairyEggs),
            ]
        );
        let onion = &expected[1];
        assert_eq!(onion.items, [1, 2, 3].map(Uuid::from_u128));
        assert_eq!(onion.recipes, [r1, r2]);
        // One item has no quantity, so the known ones are shown, not summed.
        assert_eq!(onion.quantity.as_deref(), Some("1 · ½"));

        for _ in 0..items.len() {
            items.rotate_left(1);
            assert_eq!(lines(&items), expected);
            items.reverse();
            assert_eq!(lines(&items), expected);
        }
    }
}
