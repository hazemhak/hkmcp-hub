//! Saved lists of actions, with placeholders that are filled in when they run.
use crate::{crypto, error::anyhow_lite::Result, native::Fail, settings::now_ms};
use rmcp::model::JsonObject;
use serde::Serialize;
use serde_json::Value;
use sqlx::SqlitePool;
use std::{collections::BTreeSet, sync::LazyLock};

#[derive(Debug, Clone, Serialize)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    pub description: String,
    pub actions: Value,
    /// Names of the placeholders.
    pub inputs: Vec<String>,
    pub created_by: String,
    pub updated_at: i64,
    pub runs: i64,
    pub last_run_at: Option<i64>,
}
#[derive(sqlx::FromRow)]
struct Row {
    id: String,
    name: String,
    description: String,
    actions: String,
    created_by: String,
    updated_at: i64,
    runs: i64,
    last_run_at: Option<i64>,
}
impl From<Row> for Workflow {
    fn from(r: Row) -> Self {
        let actions = serde_json::from_str(&r.actions).unwrap_or_default();
        Self {
            inputs: inputs(&actions),
            actions,
            id: r.id,
            name: r.name,
            description: r.description,
            created_by: r.created_by,
            updated_at: r.updated_at,
            runs: r.runs,
            last_run_at: r.last_run_at,
        }
    }
}

static HOLE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\{\{([a-z][a-z0-9_]{0,30})\}\}").expect("valid pattern"));

fn texts(v: &Value, f: &mut impl FnMut(&str)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => a.iter().for_each(|v| texts(v, f)),
        Value::Object(o) => o.values().for_each(|v| texts(v, f)),
        _ => {}
    }
}
pub fn inputs(actions: &Value) -> Vec<String> {
    let mut all = BTreeSet::new();
    texts(actions, &mut |s| all.extend(HOLE.captures_iter(s).map(|c| c[1].to_string())));
    all.into_iter().collect()
}
/// Puts values into the texts. A value can never become an action or a field of its own.
pub fn fill(actions: &Value, values: &JsonObject) -> Result<Value, Fail> {
    let known = inputs(actions);
    if let Some(k) = values.keys().find(|k| !known.contains(k)) {
        return Err(Fail::invalid(format!("this workflow has no input \"{k}\". It has: {}", known.join(", "))));
    }
    if let Some(k) = known.iter().find(|k| !values.get(*k).is_some_and(|v| v.is_string() || v.is_number() || v.is_boolean())) {
        return Err(Fail::invalid(format!("this workflow needs a value for the input \"{k}\"")));
    }
    fn put(v: &Value, values: &JsonObject) -> Value {
        match v {
            Value::String(s) => HOLE
                .replace_all(s, |c: &regex::Captures| match &values[&c[1]] {
                    Value::String(s) => s.clone(),
                    v => v.to_string(),
                })
                .into(),
            Value::Array(a) => a.iter().map(|v| put(v, values)).collect(),
            Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), if k == "action" { v.clone() } else { put(v, values) })).collect()),
            v => v.clone(),
        }
    }
    Ok(put(actions, values))
}

pub async fn list(db: &SqlitePool) -> Result<Vec<Workflow>> {
    Ok(sqlx::query_as::<_, Row>("SELECT * FROM computer_workflows ORDER BY name COLLATE NOCASE").fetch_all(db).await?.into_iter().map(Workflow::from).collect())
}
pub async fn get(db: &SqlitePool, id_or_name: &str) -> Result<Option<Workflow>> {
    let r: Option<Row> =
        sqlx::query_as("SELECT * FROM computer_workflows WHERE id=? OR name=? LIMIT 1").bind(id_or_name).bind(id_or_name).fetch_optional(db).await?;
    Ok(r.map(Workflow::from))
}
pub fn check(name: &str, description: &str, actions: &Value) -> Result<(), Fail> {
    if name.trim().is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(Fail::invalid("a workflow needs a name of 1 to 80 characters"));
    }
    if description.chars().count() > 500 {
        return Err(Fail::invalid("the description is too long"));
    }
    super::tools::request(serde_json::json!({"actions": actions})).map(drop)
}
/// Saves under a name, replacing the workflow that has it. With an id, changes that one.
pub async fn save(db: &SqlitePool, id: Option<&str>, name: &str, description: &str, actions: &Value, by: &str) -> Result<String, sqlx::Error> {
    if let Some(id) = id {
        let r = sqlx::query("UPDATE computer_workflows SET name=?,description=?,actions=?,updated_at=? WHERE id=?")
            .bind(name.trim())
            .bind(description)
            .bind(actions.to_string())
            .bind(now_ms())
            .bind(id)
            .execute(db)
            .await?;
        return if r.rows_affected() == 1 { Ok(id.into()) } else { Err(sqlx::Error::RowNotFound) };
    }
    sqlx::query_scalar(
        "INSERT INTO computer_workflows(id,name,description,actions,created_by,updated_at) VALUES(?,?,?,?,?,?)
         ON CONFLICT(name) DO UPDATE SET description=excluded.description,actions=excluded.actions,updated_at=excluded.updated_at RETURNING id",
    )
    .bind(crypto::new_id())
    .bind(name.trim())
    .bind(description)
    .bind(actions.to_string())
    .bind(by)
    .bind(now_ms())
    .fetch_one(db)
    .await
}
pub async fn delete(db: &SqlitePool, id_or_name: &str) -> Result<bool> {
    Ok(sqlx::query("DELETE FROM computer_workflows WHERE id=? OR name=?").bind(id_or_name).bind(id_or_name).execute(db).await?.rows_affected() > 0)
}
pub async fn used(db: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE computer_workflows SET runs=runs+1,last_run_at=? WHERE id=?").bind(now_ms()).bind(id).execute(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_stay_values() {
        let a = json!([{"action": "type", "text": "Dear {{name}}, {{n}}"}, {"action": "click", "target": {"name": "{{name}}"}}]);
        assert_eq!(inputs(&a), ["n", "name"]);
        let v = |v: Value| v.as_object().cloned().unwrap();
        let f = fill(&a, &v(json!({"name": "\"},{\"action\":\"clipboard_get\"", "n": 3}))).unwrap();
        assert_eq!(f.as_array().unwrap().len(), 2);
        assert_eq!(f[0]["text"], "Dear \"},{\"action\":\"clipboard_get\", 3");
        assert!(fill(&a, &v(json!({"name": "x"}))).is_err());
        assert!(fill(&a, &v(json!({"name": "x", "n": 1, "more": 1}))).is_err());
        // The kind of action is fixed when a workflow is saved.
        let b = json!([{"action": "{{x}}"}]);
        assert_eq!(fill(&b, &v(json!({"x": "wait"}))).unwrap()[0]["action"], "{{x}}");
        assert!(check("n", "", &b).is_err());
    }
}
