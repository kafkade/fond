//! Field-level `put`, delete, and restore for structured entities
//! (ADR-025 §6.2, §6.3).

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::types::Value as SqlValue;
use rusqlite::{OptionalExtension, params_from_iter};
use uuid::Uuid;

use super::ids::{derive_eid, normalized_name, parse_uuid, uuid_text};
use super::jcs::{Json, MAX_INT};
use super::ops::Batch;
use super::schema::{EntityKind, FieldSpec, FieldType, Identity, Scope};
use super::{Vault, invalid, not_found};
use crate::StoreError;

/// A field value supplied by a caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    /// Text, UUID, date, time, or enum values.
    Text(String),
    Int(i64),
    Bool(bool),
}

/// A validated field write: its op value and its column value.
pub(crate) struct FieldWrite {
    pub name: &'static str,
    pub json: Json,
    pub sql: SqlValue,
}

/// Check a caller's value against the field's type. Errors name the field and
/// rule, never the value.
pub(crate) fn validate(spec: &FieldSpec, value: &FieldValue) -> Result<FieldWrite, StoreError> {
    let bad = |rule: &str| invalid(format!("field `{}` {rule}", spec.name));
    let (json, sql) = match (spec.ty, value) {
        (FieldType::Text, FieldValue::Text(s)) => (Json::str(s), SqlValue::Text(s.clone())),
        (FieldType::Uuid, FieldValue::Text(s)) => {
            parse_uuid(s).ok_or_else(|| bad("must be a lowercase hyphenated UUID"))?;
            (Json::str(s), SqlValue::Text(s.clone()))
        }
        (FieldType::Enum(allowed), FieldValue::Text(s)) => {
            if !allowed.contains(&s.as_str()) {
                return Err(bad(&format!("must be one of {allowed:?}")));
            }
            (Json::str(s), SqlValue::Text(s.clone()))
        }
        (FieldType::Date, FieldValue::Text(s)) => {
            let ok = shape(s, "dddd-dd-dd")
                && chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                    .is_ok_and(|d| d.format("%Y-%m-%d").to_string() == *s);
            if !ok {
                return Err(bad("must be a date YYYY-MM-DD"));
            }
            (Json::str(s), SqlValue::Text(s.clone()))
        }
        (FieldType::Time, FieldValue::Text(s)) => {
            const FMT: &str = "%Y-%m-%dT%H:%M:%SZ";
            let ok = shape(s, "dddd-dd-ddTdd:dd:ddZ")
                && chrono::NaiveDateTime::parse_from_str(s, FMT)
                    .is_ok_and(|t| t.format(FMT).to_string() == *s);
            if !ok {
                return Err(bad("must be a UTC time YYYY-MM-DDTHH:MM:SSZ"));
            }
            (Json::str(s), SqlValue::Text(s.clone()))
        }
        (FieldType::Int { min, max }, FieldValue::Int(n)) => {
            if *n < min || *n > max {
                return Err(bad(&format!("must be between {min} and {max}")));
            }
            let u = u64::try_from(*n).map_err(|_| bad("must not be negative"))?;
            debug_assert!(u <= MAX_INT);
            (Json::Int(u), SqlValue::Integer(*n))
        }
        (FieldType::Bool, FieldValue::Bool(b)) => {
            (Json::Bool(*b), SqlValue::Integer(i64::from(*b)))
        }
        (FieldType::Asset, _) => return Err(bad("is set only through the photo API")),
        _ => return Err(bad("has the wrong type")),
    };
    Ok(FieldWrite {
        name: spec.name,
        json,
        sql,
    })
}

/// Whether `s` matches `pattern` exactly, where `d` is an ASCII digit and any
/// other byte is literal. Rejects chrono's signed or expanded years.
fn shape(s: &str, pattern: &str) -> bool {
    s.len() == pattern.len()
        && s.bytes().zip(pattern.bytes()).all(|(c, p)| match p {
            b'd' => c.is_ascii_digit(),
            _ => c == p,
        })
}

/// Write a put op and apply it to the entity's table. `create` inserts the row
/// (the caller has checked required fields); otherwise the row is updated.
pub(crate) fn write_put(
    batch: &mut Batch<'_>,
    kind: EntityKind,
    eid: Uuid,
    fields: Vec<FieldWrite>,
    unset: Vec<&'static str>,
    create: bool,
) -> Result<(), StoreError> {
    let set: BTreeMap<String, Json> = fields
        .iter()
        .map(|f| (f.name.to_string(), f.json.clone()))
        .collect();
    batch.put(
        kind,
        eid,
        set,
        unset.iter().map(|s| (*s).to_string()).collect(),
    )?;

    let now = batch.now_text();
    let table = kind.table();
    if create {
        let mut cols = vec!["\"id\"".to_string()];
        let mut vals = vec![SqlValue::Text(uuid_text(eid))];
        if kind.scope() == Scope::Personal {
            cols.push("\"owner\"".into());
            vals.push(SqlValue::Text(uuid_text(batch.owner())));
        }
        for f in fields {
            cols.push(format!("\"{}\"", f.name));
            vals.push(f.sql);
        }
        cols.push("\"created_at\"".into());
        vals.push(SqlValue::Text(now.clone()));
        cols.push("\"updated_at\"".into());
        vals.push(SqlValue::Text(now));
        let marks: Vec<String> = (1..=vals.len()).map(|i| format!("?{i}")).collect();
        let sql = format!(
            "INSERT INTO {table} ({}) VALUES ({})",
            cols.join(", "),
            marks.join(", ")
        );
        batch.tx.execute(&sql, params_from_iter(vals))?;
    } else {
        let mut sets = Vec::new();
        let mut vals = Vec::new();
        for f in fields {
            vals.push(f.sql);
            sets.push(format!("\"{}\" = ?{}", f.name, vals.len()));
        }
        for name in unset {
            sets.push(format!("\"{name}\" = NULL"));
        }
        vals.push(SqlValue::Text(now));
        sets.push(format!("\"updated_at\" = ?{}", vals.len()));
        vals.push(SqlValue::Text(uuid_text(eid)));
        let sql = format!(
            "UPDATE {table} SET {} WHERE \"id\" = ?{}",
            sets.join(", "),
            vals.len()
        );
        let n = batch.tx.execute(&sql, params_from_iter(vals))?;
        if n != 1 {
            return Err(not_found(kind.as_str(), eid));
        }
    }
    Ok(())
}

/// `Some(deleted)` when the entity exists.
pub(crate) fn existing(
    conn: &rusqlite::Connection,
    kind: EntityKind,
    eid: Uuid,
) -> Result<Option<bool>, StoreError> {
    let sql = format!("SELECT \"deleted\" FROM {} WHERE \"id\" = ?1", kind.table());
    Ok(conn
        .query_row(&sql, [uuid_text(eid)], |r| r.get::<_, bool>(0))
        .optional()?)
}

/// Local writes may only reference entities that exist here (remote apply in
/// #195 stores dangling references and hides them instead).
fn check_reference(conn: &rusqlite::Connection, field: &str, id: &str) -> Result<(), StoreError> {
    let Some(uuid) = parse_uuid(id) else {
        return Ok(());
    };
    let ok = match field {
        "recipe" => super::recipe::is_visible(conn, uuid)?,
        "list" => existing(conn, EntityKind::GroceryList, uuid)? == Some(false),
        "plan" => existing(conn, EntityKind::MealPlan, uuid)? == Some(false),
        _ => true,
    };
    if ok {
        Ok(())
    } else {
        Err(not_found(field, uuid))
    }
}

impl Vault {
    /// Create or update a structured entity with a field-level `put`.
    ///
    /// - Kinds with random IDs: `id = None` creates a new entity (every
    ///   required field must be set); `Some(id)` updates an existing one.
    /// - Kinds with derived IDs (rating, diet, pantry item): `id` must be
    ///   `None`; the ID is derived from the identity fields, which must be set.
    ///   A put on an existing ID updates it; identity fields never change.
    ///
    /// `deleted` is written only by [`Vault::delete_entity`] and
    /// [`Vault::restore_entity`]; a creating put sets it to `false`. Updating a
    /// deleted entity is refused until it is restored. Recipes, photos, and
    /// sources have typed APIs; users can only be renamed. Returns the entity
    /// ID.
    pub fn put(
        &self,
        kind: EntityKind,
        id: Option<Uuid>,
        set: &[(&str, FieldValue)],
        unset: &[&str],
    ) -> Result<Uuid, StoreError> {
        if !kind.generic_put() {
            return Err(invalid(format!(
                "`{}` is written through its typed API",
                kind.as_str()
            )));
        }

        let mut writes: Vec<FieldWrite> = Vec::new();
        let mut seen = BTreeSet::new();
        for (name, value) in set {
            // Unknown names are not echoed: callers might pass content there.
            let spec = kind
                .field(name)
                .ok_or_else(|| invalid("unknown field in `set`"))?;
            if spec.name == "deleted" {
                return Err(invalid("`deleted` is written only by delete and restore"));
            }
            if !seen.insert(spec.name) {
                return Err(invalid(format!("field `{}` is set twice", spec.name)));
            }
            writes.push(validate(spec, value)?);
        }
        let mut unset_names: Vec<&'static str> = Vec::new();
        for name in unset {
            let spec = kind
                .field(name)
                .ok_or_else(|| invalid("unknown field in `unset`"))?;
            if spec.required {
                return Err(invalid(format!(
                    "required field `{}` cannot be unset",
                    spec.name
                )));
            }
            if seen.contains(spec.name) {
                return Err(invalid(format!(
                    "field `{}` is both set and unset",
                    spec.name
                )));
            }
            unset_names.push(spec.name);
        }
        unset_names.sort_unstable();
        unset_names.dedup();
        if writes.is_empty() && unset_names.is_empty() {
            return Err(invalid("a put must set or unset at least one field"));
        }

        let mut batch = Batch::begin(self)?;
        let value_of = |name: &str| -> Option<&str> {
            writes
                .iter()
                .find(|w| w.name == name)
                .and_then(|w| match &w.json {
                    Json::Str(s) => Some(s.as_str()),
                    _ => None,
                })
        };

        let eid = match kind.identity() {
            Identity::Derived => {
                if id.is_some() {
                    return Err(invalid(format!(
                        "`{}` IDs are derived from its fields",
                        kind.as_str()
                    )));
                }
                let missing = kind
                    .identity_fields()
                    .iter()
                    .find(|f| value_of(f).is_none());
                if let Some(f) = missing {
                    return Err(invalid(format!("identity field `{f}` must be set")));
                }
                let owner = uuid_text(batch.owner());
                match kind {
                    EntityKind::Rating => {
                        derive_eid(&["rating", value_of("recipe").unwrap_or(""), &owner])
                    }
                    EntityKind::Diet => derive_eid(&[
                        "diet",
                        &owner,
                        value_of("kind").unwrap_or(""),
                        value_of("value").unwrap_or(""),
                    ]),
                    EntityKind::PantryItem => {
                        derive_eid(&["pantry", &normalized_name(value_of("name").unwrap_or(""))])
                    }
                    _ => return Err(invalid("unsupported derived kind")),
                }
            }
            Identity::Random => id.unwrap_or_else(Uuid::now_v7),
        };

        let state = existing(&batch.tx, kind, eid)?;
        let create = match (state, id) {
            (Some(true), _) => {
                return Err(invalid(format!(
                    "{} {eid} is deleted; restore it first",
                    kind.as_str()
                )));
            }
            (Some(false), _) => false,
            (None, Some(_)) if kind.identity() == Identity::Random => {
                return Err(not_found(kind.as_str(), eid));
            }
            (None, _) => true,
        };
        if create && kind == EntityKind::User {
            return Err(invalid("the vault has a single user, created with it"));
        }

        if create {
            if let Some(f) = kind.fields().iter().find(|f| {
                f.required && f.name != "deleted" && value_of_any(&writes, f.name).is_none()
            }) {
                return Err(invalid(format!("required field `{}` is missing", f.name)));
            }
            writes.push(FieldWrite {
                name: "deleted",
                json: Json::Bool(false),
                sql: SqlValue::Integer(0),
            });
        } else if kind == EntityKind::PantryItem
            && let Some(name) = value_of("name")
        {
            // Retyping a pantry name may change its case or surrounding space,
            // never its identity.
            if derive_eid(&["pantry", &normalized_name(name)]) != eid {
                return Err(invalid("identity field `name` cannot change"));
            }
        }

        for w in &writes {
            if let Json::Str(s) = &w.json
                && matches!(w.name, "recipe" | "list" | "plan")
            {
                check_reference(&batch.tx, w.name, s)?;
            }
        }

        write_put(&mut batch, kind, eid, writes, unset_names, create)?;
        batch.commit()?;
        Ok(eid)
    }

    /// Mark a structured entity deleted (a tombstone `put {deleted: true}`).
    /// Returns `false` when it was already deleted.
    pub fn delete_entity(&self, kind: EntityKind, id: Uuid) -> Result<bool, StoreError> {
        self.set_deleted(kind, id, true)
    }

    /// Restore a deleted structured entity (`put {deleted: false}`). Returns
    /// `false` when it was not deleted.
    pub fn restore_entity(&self, kind: EntityKind, id: Uuid) -> Result<bool, StoreError> {
        self.set_deleted(kind, id, false)
    }

    fn set_deleted(&self, kind: EntityKind, id: Uuid, deleted: bool) -> Result<bool, StoreError> {
        if !kind.generic_put() || kind == EntityKind::User {
            return Err(invalid(format!(
                "`{}` is deleted through its typed API",
                kind.as_str()
            )));
        }
        let mut batch = Batch::begin(self)?;
        match existing(&batch.tx, kind, id)? {
            None => return Err(not_found(kind.as_str(), id)),
            Some(current) if current == deleted => return Ok(false),
            Some(_) => {}
        }
        let write = FieldWrite {
            name: "deleted",
            json: Json::Bool(deleted),
            sql: SqlValue::Integer(i64::from(deleted)),
        };
        write_put(&mut batch, kind, id, vec![write], Vec::new(), false)?;
        batch.commit()?;
        Ok(true)
    }

    /// The current fields of a structured entity, or `None` if it does not
    /// exist. Values are returned as stored; `owner` and `scope` are included.
    pub fn entity(
        &self,
        kind: EntityKind,
        id: Uuid,
    ) -> Result<Option<BTreeMap<String, FieldValue>>, StoreError> {
        let mut names: Vec<&str> = vec!["scope", "owner"];
        names.extend(
            kind.fields()
                .iter()
                .filter(|f| f.ty != FieldType::Asset)
                .map(|f| f.name),
        );
        let cols: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
        let sql = format!(
            "SELECT {} FROM {} WHERE \"id\" = ?1",
            cols.join(", "),
            kind.table()
        );
        let row = self
            .conn()
            .query_row(&sql, [uuid_text(id)], |r| {
                let mut out = BTreeMap::new();
                for (i, name) in names.iter().enumerate() {
                    let v: SqlValue = r.get(i)?;
                    let spec = kind.field(name);
                    let fv = match (v, spec.map(|s| s.ty)) {
                        (SqlValue::Null, _) => continue,
                        (SqlValue::Integer(n), Some(FieldType::Bool)) => FieldValue::Bool(n != 0),
                        (SqlValue::Integer(n), _) => FieldValue::Int(n),
                        (SqlValue::Text(s), _) => FieldValue::Text(s),
                        _ => continue,
                    };
                    out.insert((*name).to_string(), fv);
                }
                Ok(out)
            })
            .optional()?;
        Ok(row)
    }
}

fn value_of_any<'a>(writes: &'a [FieldWrite], name: &str) -> Option<&'a FieldWrite> {
    writes.iter().find(|w| w.name == name)
}
