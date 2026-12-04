//! Entity kinds and their fields (ADR-025 §6.3, schema 1).

/// Entity schema version written into every op.
pub const ENTITY_SCHEMA: u64 = 1;

/// Every synced entity kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityKind {
    Recipe,
    Photo,
    Source,
    Note,
    Rating,
    CookLog,
    User,
    Diet,
    PantryItem,
    GroceryList,
    GroceryItem,
    MealPlan,
    MealEntry,
}

/// Household data is shared; personal data carries an owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Household,
    Personal,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Household => "household",
            Scope::Personal => "personal",
        }
    }
}

/// How an entity's ID is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Identity {
    /// A fresh UUIDv7.
    Random,
    /// Derived from fields (ADR-025 §6.3 "Derived IDs").
    Derived,
}

/// A field's value type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    /// Lowercase hyphenated UUID.
    Uuid,
    /// Any string, stored exactly.
    Text,
    /// One of a fixed set of strings.
    Enum(&'static [&'static str]),
    Int {
        min: i64,
        max: i64,
    },
    Bool,
    /// `YYYY-MM-DD`.
    Date,
    /// UTC RFC 3339 with seconds and `Z`, no fraction.
    Time,
    /// An asset reference; set only by the typed photo API.
    Asset,
}

#[derive(Debug, Clone, Copy)]
pub struct FieldSpec {
    pub name: &'static str,
    pub ty: FieldType,
    pub required: bool,
}

const fn req(name: &'static str, ty: FieldType) -> FieldSpec {
    FieldSpec {
        name,
        ty,
        required: true,
    }
}

const fn opt(name: &'static str, ty: FieldType) -> FieldSpec {
    FieldSpec {
        name,
        ty,
        required: false,
    }
}

const DELETED: FieldSpec = req("deleted", FieldType::Bool);
const TEXT: FieldType = FieldType::Text;
const UUID: FieldType = FieldType::Uuid;
const TIME: FieldType = FieldType::Time;
const DATE: FieldType = FieldType::Date;

const RECIPE: &[FieldSpec] = &[req("slug", TEXT)];
const PHOTO: &[FieldSpec] = &[
    req("recipe", UUID),
    req("asset", FieldType::Asset),
    req("pos", FieldType::Int { min: 0, max: 999 }),
    DELETED,
];
const SOURCE: &[FieldSpec] = &[
    req("recipe", UUID),
    req(
        "namespace",
        FieldType::Enum(&["paprika", "url", "cook", "capture"]),
    ),
    req("key", TEXT),
    req("imported", TIME),
    DELETED,
    opt("label", TEXT),
];
const NOTE: &[FieldSpec] = &[req("recipe", UUID), req("body", TEXT), DELETED];
const RATING: &[FieldSpec] = &[
    req("recipe", UUID),
    req("score", FieldType::Int { min: 1, max: 5 }),
    DELETED,
];
const COOK_LOG: &[FieldSpec] = &[
    req("recipe", UUID),
    req("started", TIME),
    req("finished", TIME),
    DELETED,
    opt("steps_done", FieldType::Int { min: 0, max: 9999 }),
    opt("steps_total", FieldType::Int { min: 0, max: 9999 }),
    opt("notes", TEXT),
];
const USER: &[FieldSpec] = &[req("name", TEXT), DELETED];
const DIET: &[FieldSpec] = &[
    req("kind", FieldType::Enum(&["allergen", "pref"])),
    req("value", TEXT),
    DELETED,
];
const PANTRY_ITEM: &[FieldSpec] = &[
    req("name", TEXT),
    req("present", FieldType::Bool),
    DELETED,
    opt("qty", TEXT),
    opt("unit", TEXT),
    opt("par", TEXT),
    opt("expiry", DATE),
];
const GROCERY_LIST: &[FieldSpec] = &[req("name", TEXT), DELETED];
const GROCERY_ITEM: &[FieldSpec] = &[
    req("list", UUID),
    req("name", TEXT),
    req("checked", FieldType::Bool),
    DELETED,
    opt("qty", TEXT),
    opt("unit", TEXT),
    opt("aisle", TEXT),
    opt("recipe", UUID),
];
const MEAL_PLAN: &[FieldSpec] = &[req("name", TEXT), DELETED, opt("start", DATE)];
const MEAL_ENTRY: &[FieldSpec] = &[
    req("plan", UUID),
    req("date", DATE),
    req("meal", TEXT),
    req("recipe", UUID),
    DELETED,
];

impl EntityKind {
    pub const ALL: [EntityKind; 13] = [
        EntityKind::Recipe,
        EntityKind::Photo,
        EntityKind::Source,
        EntityKind::Note,
        EntityKind::Rating,
        EntityKind::CookLog,
        EntityKind::User,
        EntityKind::Diet,
        EntityKind::PantryItem,
        EntityKind::GroceryList,
        EntityKind::GroceryItem,
        EntityKind::MealPlan,
        EntityKind::MealEntry,
    ];

    /// The `entity` value in ops.
    pub fn as_str(self) -> &'static str {
        match self {
            EntityKind::Recipe => "recipe",
            EntityKind::Photo => "photo",
            EntityKind::Source => "source",
            EntityKind::Note => "note",
            EntityKind::Rating => "rating",
            EntityKind::CookLog => "cook_log",
            EntityKind::User => "user",
            EntityKind::Diet => "diet",
            EntityKind::PantryItem => "pantry_item",
            EntityKind::GroceryList => "grocery_list",
            EntityKind::GroceryItem => "grocery_item",
            EntityKind::MealPlan => "meal_plan",
            EntityKind::MealEntry => "meal_entry",
        }
    }

    /// The vault table holding this entity's current state.
    pub(crate) fn table(self) -> &'static str {
        match self {
            EntityKind::Recipe => "recipes",
            EntityKind::Photo => "photos",
            EntityKind::Source => "sources",
            EntityKind::Note => "notes",
            EntityKind::Rating => "ratings",
            EntityKind::CookLog => "cook_logs",
            EntityKind::User => "users",
            EntityKind::Diet => "diets",
            EntityKind::PantryItem => "pantry_items",
            EntityKind::GroceryList => "grocery_lists",
            EntityKind::GroceryItem => "grocery_items",
            EntityKind::MealPlan => "meal_plans",
            EntityKind::MealEntry => "meal_entries",
        }
    }

    pub fn scope(self) -> Scope {
        match self {
            EntityKind::Note | EntityKind::Rating | EntityKind::CookLog | EntityKind::Diet => {
                Scope::Personal
            }
            _ => Scope::Household,
        }
    }

    pub fn identity(self) -> Identity {
        match self {
            EntityKind::Source | EntityKind::Rating | EntityKind::Diet | EntityKind::PantryItem => {
                Identity::Derived
            }
            // A recipe created by import has a derived ID; the typed API
            // handles that case.
            _ => Identity::Random,
        }
    }

    /// Fields that determine a derived ID and so can never change.
    pub(crate) fn identity_fields(self) -> &'static [&'static str] {
        match self {
            EntityKind::Rating => &["recipe"],
            EntityKind::Diet => &["kind", "value"],
            EntityKind::PantryItem => &["name"],
            EntityKind::Source => &["namespace", "key"],
            _ => &[],
        }
    }

    /// Fields of the entity, `deleted` included where the entity has it.
    pub fn fields(self) -> &'static [FieldSpec] {
        match self {
            EntityKind::Recipe => RECIPE,
            EntityKind::Photo => PHOTO,
            EntityKind::Source => SOURCE,
            EntityKind::Note => NOTE,
            EntityKind::Rating => RATING,
            EntityKind::CookLog => COOK_LOG,
            EntityKind::User => USER,
            EntityKind::Diet => DIET,
            EntityKind::PantryItem => PANTRY_ITEM,
            EntityKind::GroceryList => GROCERY_LIST,
            EntityKind::GroceryItem => GROCERY_ITEM,
            EntityKind::MealPlan => MEAL_PLAN,
            EntityKind::MealEntry => MEAL_ENTRY,
        }
    }

    pub(crate) fn field(self, name: &str) -> Option<&'static FieldSpec> {
        self.fields().iter().find(|f| f.name == name)
    }

    /// Whether the generic field-level put may write this kind. Recipes,
    /// photos, and sources have typed APIs.
    pub(crate) fn generic_put(self) -> bool {
        !matches!(
            self,
            EntityKind::Recipe | EntityKind::Photo | EntityKind::Source
        )
    }
}
