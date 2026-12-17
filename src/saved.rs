//! Saved searches belong to the selected account's database. Local searches
//! use the folder open at invocation time, even if saved from a different one.
use crate::{
    Result,
    sqlite::{Db, Value::*},
    store::Store,
};
use serde_json::{Value, json};

fn save(db: &Db, item: &Value) -> Result<i64> {
    let name = item["name"].as_str().unwrap_or_default().trim();
    let query = item["query"].as_str().unwrap_or_default().trim();
    let global = item["global"]
        .as_bool()
        .ok_or("Elige el ámbito de búsqueda")?;
    if name.is_empty() || name.chars().count() > 120 || name.contains(char::is_control) {
        return Err("Escribe un nombre de hasta 120 caracteres".into());
    }
    if query.is_empty() || query.to_lowercase().len() > 2048 || query.contains(char::is_control) {
        return Err("Escribe una consulta de hasta 2048 bytes en una sola línea".into());
    }
    let id = item["id"].as_i64().unwrap_or(0);
    let folded = name.to_lowercase();
    let values = [
        Text(name),
        Text(&folded),
        Text(query),
        Int(global.into()),
        Int(id),
    ];
    if id == 0 {
        if db.exec(
            "INSERT INTO rustbird_saved_searches(name, folded, query, global_search)
             VALUES(?,?,?,?) ON CONFLICT(folded) DO NOTHING",
            &values[..4],
        )? == 1
        {
            return Ok(db.last_id());
        }
    } else if db.exec(
        "UPDATE OR IGNORE rustbird_saved_searches SET name=?, folded=?, query=?, global_search=?
         WHERE id=?",
        &values,
    )? == 1
    {
        return Ok(id);
    }
    Err("Este nombre ya está en uso o la búsqueda se eliminó en otra ventana".into())
}

pub fn run(
    store: &Store,
    mut ui: impl FnMut(&str, Value) -> Value,
    query: &str,
    global: bool,
) -> Result<Option<(String, bool)>> {
    let db = store.connection();
    db.exec(
        "CREATE TABLE IF NOT EXISTS rustbird_saved_searches(
         id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, folded TEXT NOT NULL UNIQUE,
         query TEXT NOT NULL, global_search INTEGER NOT NULL)",
        &[],
    )?;
    let account = store.setting("email")?;
    let mut selected = 0;
    let mut draft = Value::Null;
    let mut notice = "";
    loop {
        let rows = db.query(
            "SELECT id, name, query, global_search FROM rustbird_saved_searches ORDER BY folded",
            &[],
            |r| json!({"id":r.int(0),"name":r.text(1),"query":r.text(2),"global":r.int(3) != 0}),
        )?;
        let answer = ui(
            "saved",
            json!({
                "rows":rows, "selected":selected, "draft":draft, "notice":notice,
                "account":account, "query":query.trim(), "global":global,
            }),
        );
        let id = answer["id"].as_i64().unwrap_or(0);
        draft = Value::Null;
        match answer["action"].as_str() {
            Some("save") => match save(db, &answer) {
                Ok(id) => {
                    selected = id;
                    notice = "Búsqueda guardada";
                }
                Err(error) => {
                    draft = answer;
                    notice = "";
                    ui("error", json!({"text":error.to_string()}));
                }
            },
            Some("delete") => {
                db.exec("DELETE FROM rustbird_saved_searches WHERE id=?", &[Int(id)])?;
                selected = 0;
                notice = "Búsqueda eliminada";
            }
            Some("open") => {
                let row = rows
                    .iter()
                    .find(|r| r["id"] == id)
                    .ok_or("No se encuentra la búsqueda")?;
                let query = row["query"].as_str().ok_or("Falta la consulta")?;
                return Ok(Some((query.to_owned(), row["global"] == true)));
            }
            _ => return Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn save_reopen_edit_apply_and_delete_in_one_account() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "rustbird-search-{}-{}",
            std::process::id(),
            time::OffsetDateTime::now_utc().unix_timestamp_nanos()
        ));
        std::fs::create_dir(&dir)?;
        let path = dir.join("test.sqlite");
        let query = "etiqueta:trabajo asunto:\"nueva reunión\" -hotel";
        let mut id = 0;
        run(
            &Store::open(&path)?,
            |cmd, data| {
                assert_eq!(cmd, "saved");
                if data["rows"] == json!([]) {
                    return json!({"action":"save","name":"Reuniones","query":data["query"],"global":data["global"]});
                }
                id = data["selected"].as_i64().unwrap();
                json!({})
            },
            query,
            true,
        )?;
        assert_ne!(id, 0);
        let db = Store::open(&path)?;
        let open = |_: &str, _: Value| json!({"action":"open","id":id});
        assert_eq!(run(&db, open, "", false)?, Some((query.into(), true)));
        let other = Store::open(Path::new(":memory:"))?;
        assert!(run(&other, open, "", false).is_err());
        let next = run(
            &db,
            |_, data| {
                if data["selected"] == 0 {
                    json!({"action":"save","id":id,"name":"Correos de Ana","query":"de:ana","global":false})
                } else {
                    open("saved", data)
                }
            },
            "",
            true,
        )?;
        assert_eq!(next, Some(("de:ana".into(), false)));
        run(
            &db,
            |_, data| {
                if data["rows"] == json!([]) {
                    json!({})
                } else {
                    json!({"action":"delete","id":id})
                }
            },
            "",
            false,
        )?;
        assert!(run(&db, open, "", false).is_err());
        drop(db);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn reject_invalid_or_duplicate_names_without_overwriting() -> Result<()> {
        let db = Store::open(Path::new(":memory:"))?;
        run(&db, |_, _| json!({}), "", false)?;
        let add = |name: &str, query: &str| {
            save(
                db.connection(),
                &json!({"name":name,"query":query,"global":true}),
            )
        };
        let id = add("Día", "es:pendiente")?;
        assert!(add(" DÍA ", "es:leído").is_err());
        assert!(add("", "de:ana").is_err());
        assert!(add("Filtro", " ").is_err());
        assert!(add("Filtro", &"x".repeat(2049)).is_err());
        let result = run(&db, |_, _| json!({"action":"open","id":id}), "", false)?;
        assert_eq!(result, Some(("es:pendiente".into(), true)));
        Ok(())
    }
}
