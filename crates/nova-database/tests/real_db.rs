//! Migración sobre una copia real de `nova.db` (se salta si no se indica):
//! `NOVA_REAL_DB=/ruta/copia/nova.db cargo test -p nova-database --test real_db -- --nocapture`

#[test]
fn migrates_a_real_database_keeping_its_data() {
    let Some(path) = std::env::var_os("NOVA_REAL_DB") else { return };
    let before: Vec<(String, String, String)> = {
        let c = rusqlite::Connection::open(&path).unwrap();
        let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        println!("versión antes: {v}");
        let mut st = c.prepare("SELECT id, name, install_state FROM games ORDER BY id").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().collect::<Result<_, _>>().unwrap()
    };
    let sessions_before: i64 =
        rusqlite::Connection::open(&path).unwrap().query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0)).unwrap();
    let db = nova_database::Database::open(std::path::Path::new(&path)).unwrap();
    let games = db.library().list(true).unwrap();
    println!("juegos tras migrar: {:?}", games.iter().map(|g| (&g.name, g.install_state, g.owned_via)).collect::<Vec<_>>());
    assert_eq!(games.len(), before.len(), "no se pierde ningún juego");
    for (id, name, state) in &before {
        let g = games.iter().find(|g| g.id.0 == *id).expect("mismo id");
        assert_eq!((&g.detected_name.clone().unwrap_or(g.name.clone()), g.install_state.key()), (name, state.as_str()));
    }
    drop(db);
    let c = rusqlite::Connection::open(&path).unwrap();
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    let sessions_after: i64 = c.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0)).unwrap();
    println!("versión después: {v}; sesiones {sessions_before} → {sessions_after}");
    assert_eq!(v, nova_database::migrations::SCHEMA_VERSION);
    assert_eq!(sessions_before, sessions_after);
}
