use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// A recipe as stored in Paprika's gzipped JSON format.
///
/// All fields are optional except `name` to handle partial exports and
/// version differences. Fields are read tolerantly: `null` is the same as
/// missing, numbers are accepted where text is expected, and `on_favorites`
/// may be a bool or `0`/`1`. Unknown fields are captured by `extra` via
/// `serde(flatten)` for forward compatibility. Photo data (`photo_data` and
/// `photos`) never lands in `extra`: [`PaprikaRecipe::from_json_value`] moves
/// it into [`RawPhotos`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaprikaRecipe {
    #[serde(default, deserialize_with = "lenient_name")]
    pub name: String,

    #[serde(default, deserialize_with = "lenient_text")]
    pub uid: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub ingredients: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub directions: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub notes: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub servings: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub prep_time: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub cook_time: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub total_time: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub source: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub source_url: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub image_url: Option<String>,
    /// A photo file name; Paprika's internal field, never read.
    #[serde(default, skip_deserializing)]
    pub photo: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub photo_url: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub photo_hash: Option<String>,
    #[serde(default, deserialize_with = "lenient_categories")]
    pub categories: Option<Vec<String>>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub nutrition: Option<String>,
    /// The nutrition text as Paprika exports it.
    #[serde(
        default,
        deserialize_with = "lenient_text",
        skip_serializing_if = "Option::is_none"
    )]
    pub nutritional_info: Option<String>,
    #[serde(default, deserialize_with = "lenient_rating")]
    pub rating: Option<i32>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub difficulty: Option<String>,
    #[serde(default, rename = "yield", deserialize_with = "lenient_text")]
    pub recipe_yield: Option<String>,
    #[serde(default, deserialize_with = "lenient_flag")]
    pub on_favorites: Option<bool>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub created: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    pub hash: Option<String>,
    #[serde(default)]
    pub scale: Option<serde_json::Value>,

    /// Captures any fields not explicitly modeled, for forward compatibility.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// The base64 photo data of one Paprika entry, taken out of its JSON before
/// the rest is read into a [`PaprikaRecipe`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawPhotos {
    /// `photo_data`: the recipe's main photo, as base64 text.
    pub main: Option<String>,
    /// `photos[].data`: the gallery, as base64 text, in array order. Gallery
    /// items without data are left out.
    pub gallery: Vec<String>,
}

impl RawPhotos {
    /// Remove `photo_data` and `photos` from a recipe's JSON object.
    pub fn take_from(object: &mut Map<String, Value>) -> Self {
        let main = match object.remove("photo_data") {
            Some(Value::String(s)) if !s.trim().is_empty() => Some(s),
            _ => None,
        };
        let gallery = match object.remove("photos") {
            Some(Value::Array(items)) => items
                .into_iter()
                .filter_map(|item| match item {
                    Value::String(s) => Some(s),
                    Value::Object(mut o) => match o.remove("data") {
                        Some(Value::String(s)) => Some(s),
                        _ => None,
                    },
                    _ => None,
                })
                .filter(|s| !s.trim().is_empty())
                .collect(),
            _ => Vec::new(),
        };
        Self { main, gallery }
    }
}

impl PaprikaRecipe {
    /// Read a recipe from its parsed JSON, moving its photo data into
    /// [`RawPhotos`] so that `extra` never holds photo strings.
    pub fn from_json_value(mut value: Value) -> Result<(Self, RawPhotos), serde_json::Error> {
        let photos = match value.as_object_mut() {
            Some(object) => RawPhotos::take_from(object),
            None => RawPhotos::default(),
        };
        let recipe = serde_json::from_value(value)?;
        Ok((recipe, photos))
    }
}

fn text_of(value: Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn lenient_text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<Value>::deserialize(d)?.and_then(text_of))
}

fn lenient_name<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(lenient_text(d)?.unwrap_or_default())
}

fn lenient_categories<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::Array(items)) => Some(items.into_iter().filter_map(text_of).collect()),
        Some(Value::String(s)) => Some(vec![s]),
        _ => None,
    })
}

fn lenient_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::Bool(b)) => Some(b),
        Some(Value::Number(n)) => match n.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        _ => None,
    })
}

/// A whole-number rating, kept even when out of range so the converter can
/// say so; anything else reads as no rating.
fn lenient_rating<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i32>, D::Error> {
    let number = match Option::<Value>::deserialize(d)? {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    };
    Ok(number.map(|n| i32::try_from(n).unwrap_or(if n < 0 { i32::MIN } else { i32::MAX })))
}

/// Entry parse result from archive iteration.
#[derive(Debug)]
pub struct ParsedEntry {
    pub entry_name: String,
    pub result: Result<PaprikaRecipe, String>,
}
