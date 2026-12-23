mod common;

use common::TestDir;
use khonsu_core::{AccessMode, Graph, Language, OpenError, QueryOptions};
use serde_json::{json, Map};

fn run(graph: &mut Graph, language: Language, text: &str) -> khonsu_core::QueryResult {
    graph.run(language, text, &Map::new(), QueryOptions::default()).unwrap()
}

#[test]
fn create_query_and_read_back_nodes_and_relationships() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    run(&mut graph, Language::Cypher, "CREATE (:Host {name: 'web'})-[:RUNS {since: 2020}]->(:Service {name: 'api'})");

    let result = run(&mut graph, Language::Cypher, "MATCH (h:Host)-[r:RUNS]->(s:Service) RETURN h, r, s");
    assert_eq!(result.row_count, 1);
    let data = result.graph.expect("graph elements");
    assert_eq!(data.nodes.len(), 2);
    assert_eq!(data.edges.len(), 1);
    assert_eq!(data.edges[0].rel_type, "RUNS");
    assert!(data.dangling_endpoints().is_empty());

    let scalar = run(&mut graph, Language::Cypher, "MATCH (n:Host) RETURN n.name AS name");
    assert_eq!(scalar.rows, vec![vec![json!("web")]]);
    assert!(scalar.graph.is_none());

    let host = data.nodes.iter().find(|n| n.labels == ["Host"]).unwrap().id;
    let around = graph.neighbors(host, 50).unwrap();
    assert_eq!(around.nodes.len(), 2);
    assert_eq!(around.edges.len(), 1);
}

#[test]
fn cypher_columns_keep_the_return_order() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    run(&mut graph, Language::Cypher, "CREATE (:Service {name: 'cart', cpu: '200m'})");

    let result = run(&mut graph, Language::Cypher, "MATCH (s:Service) RETURN s.name AS service, s.cpu, count(s) AS n");
    assert_eq!(result.columns, ["service", "s.cpu", "n"]);
    assert_eq!(result.rows, vec![vec![json!("cart"), json!("200m"), json!(1)]]);

    let none = run(&mut graph, Language::Cypher, "MATCH (s:Service {name: 'gone'}) RETURN s.name AS service, s.cpu");
    assert_eq!((none.columns, none.row_count), (vec!["service".to_string(), "s.cpu".to_string()], 0));
}

#[test]
fn parameters_truncation_and_error_positions() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    for i in 0..5 {
        let mut params = Map::new();
        params.insert("k".into(), json!(i));
        graph.run(Language::Cypher, "CREATE (:Item {k: $k})", &params, QueryOptions::default()).unwrap();
    }
    let result = graph
        .run(Language::Cypher, "MATCH (n:Item) RETURN n.k AS k", &Map::new(), QueryOptions { max_rows: 2 })
        .unwrap();
    assert_eq!(result.row_count, 5);
    assert_eq!(result.rows.len(), 2);
    assert!(result.truncated);

    let err = graph.run(Language::Cypher, "MATCH (n) RETURN n LIMIT", &Map::new(), QueryOptions::default()).unwrap_err();
    assert_eq!(err.kind, "parse");
    assert_eq!(err.line, Some(1));
    assert!(err.column.is_some());

    let err = graph.run(Language::Sql, "SELEC 1", &Map::new(), QueryOptions::default()).unwrap_err();
    assert_eq!((err.line, err.column), (Some(1), Some(1)));
}

#[test]
fn sql_tables_explain_and_schema() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    run(&mut graph, Language::Sql, "CREATE TABLE assets (id BIGINT PRIMARY KEY, name TEXT)");
    run(&mut graph, Language::Sql, "INSERT INTO assets (id, name) VALUES (1, 'db')");
    let mut params = Map::new();
    params.insert("1".into(), json!(1));
    let rows = graph.run(Language::Sql, "SELECT name FROM assets WHERE id = $1", &params, QueryOptions::default()).unwrap();
    assert_eq!(rows.rows, vec![vec![json!("db")]]);

    run(&mut graph, Language::Cypher, "CREATE (:Host {name: 'a'})-[:RUNS {port: 1}]->(:Service {name: 'b'})");
    run(&mut graph, Language::Cypher, "CREATE (:Host {name: 'c', cpu: 4})");

    let plan = graph.explain(Language::Cypher, "MATCH (n:Host) RETURN n").unwrap();
    assert!(plan.contains("label:Host"), "{plan}");
    let explained = run(&mut graph, Language::Cypher, "EXPLAIN MATCH (n:Host) RETURN n");
    assert_eq!(explained.columns, ["plan"]);

    let schema = graph.schema().unwrap();
    let host = schema.labels.iter().find(|l| l.name == "Host").expect("Host label");
    assert_eq!(host.count, 2);
    assert!(host.properties.contains(&"cpu".to_string()), "{schema:?}");
    let runs = schema.relationship_types.iter().find(|t| t.name == "RUNS").expect("RUNS type");
    assert_eq!(runs.count, 1);
    let assets = schema.tables.iter().find(|t| t.name == "assets").expect("assets table");
    assert_eq!(assets.columns, ["id", "name"]);
}

#[test]
fn writer_lock_and_read_only_access() {
    let dir = TestDir::new();
    let mut writer = Graph::create(dir.graph(), "KhonsuGraph").unwrap();
    run(&mut writer, Language::Cypher, "CREATE (:Host {name: 'a'})");

    match Graph::open(dir.graph(), AccessMode::ReadWrite, "khonsu-cli") {
        Err(OpenError::Locked(Some(owner))) => assert_eq!(owner.program, "KhonsuGraph"),
        other => panic!("expected a lock error, got {other:?}"),
    }
    let message = Graph::open(dir.graph(), AccessMode::ReadWrite, "khonsu-cli").unwrap_err().to_string();
    assert!(message.contains("KhonsuGraph") && message.contains("one process"), "{message}");
    assert!(matches!(Graph::open(dir.graph(), AccessMode::ReadOnly, "khonsu-cli"), Err(OpenError::Locked(_))));

    drop(writer);
    let mut reader = Graph::open(dir.graph(), AccessMode::ReadOnly, "khonsu-cli").unwrap();
    assert_eq!(run(&mut reader, Language::Cypher, "MATCH (n) RETURN n").row_count, 1);
    let refused = reader
        .run(Language::Cypher, "CREATE (:Host {name: 'b'})", &Map::new(), QueryOptions::default())
        .unwrap_err();
    assert_eq!(refused.kind, "read_only", "{refused:?}");
    drop(reader);
    Graph::open(dir.graph(), AccessMode::ReadWrite, "khonsu-cli").unwrap();
}

#[test]
fn open_rejects_missing_and_non_graph_directories() {
    let dir = TestDir::new();
    assert!(matches!(Graph::open(dir.graph(), AccessMode::ReadOnly, "t"), Err(OpenError::Missing(_))));
    std::fs::create_dir_all(dir.graph()).unwrap();
    std::fs::write(dir.graph().join("notes.txt"), "x").unwrap();
    assert!(matches!(Graph::open(dir.graph(), AccessMode::ReadOnly, "t"), Err(OpenError::NotAGraph(_))));
    assert!(matches!(Graph::create(dir.graph(), "t"), Err(OpenError::NotEmpty(_))));
}

#[test]
fn reopen_keeps_data() {
    let dir = TestDir::new();
    {
        let mut graph = Graph::create(dir.graph(), "t").unwrap();
        run(&mut graph, Language::Cypher, "CREATE (:Host {name: 'kept'})");
    }
    let mut graph = Graph::open(dir.graph(), AccessMode::ReadWrite, "t").unwrap();
    let result = run(&mut graph, Language::Cypher, "MATCH (n:Host) RETURN n.name AS name");
    assert_eq!(result.rows, vec![vec![json!("kept")]]);
}

#[test]
fn scalar_in_and_json_values_survive_reopen() {
    let dir = TestDir::new();
    {
        let mut graph = Graph::create(dir.graph(), "test").unwrap();
        let params = Map::from_iter([("metadata".into(), json!(r#"{"source":"audit","count":3,"flag":true}"#))]);
        graph.run(
            Language::Cypher,
            "CREATE (:Record {metadata: $metadata})",
            &params,
            QueryOptions::default(),
        ).unwrap();
    }
    let mut graph = Graph::open(dir.graph(), AccessMode::ReadOnly, "test").unwrap();
    let params = Map::from_iter([("sources".into(), json!(["audit"]))]);
    let result = graph.run(
        Language::Cypher,
        "MATCH (n:Record) WHERE json_value(n.metadata, '$.source') IN $sources RETURN json_value(n.metadata, '$.count') AS count, json_value(n.metadata, '$.flag') AS flag, json_value(n.metadata, '$.missing') AS missing",
        &params,
        QueryOptions::default(),
    ).unwrap();
    assert_eq!(result.columns, ["count", "flag", "missing"]);
    assert_eq!(result.rows, vec![vec![json!(3), json!(true), json!(null)]]);
}

#[test]
fn vector_results_are_json_arrays_after_reopen() {
    let dir = TestDir::new();
    {
        // Initialize the directory via Graph::create so Windows gets the home durability anchor.
        let graph = Graph::create(dir.graph(), "test").unwrap();
        drop(graph);
        let config = hawdb::DatabaseConfig {
            namespace_durability_anchor: if cfg!(windows) {
                dirs::home_dir().map(|h| khonsu_core::normalize_path(&h)).filter(|h| khonsu_core::normalize_path(&dir.graph()).starts_with(h))
            } else {
                None
            },
            ..hawdb::DatabaseConfig::default()
        };
        let mut database = hawdb::Database::open_with_config(dir.graph(), config).unwrap();
        let vector = hawdb::Value::Vector(hawdb::Vector::new(&[1.25, -2.5, 0.1]).unwrap());
        database.sql_session().query(
            "CREATE TABLE embeddings (id BIGINT PRIMARY KEY, embedding VECTOR(3))", &[],
        ).unwrap();
        database.sql_session().query(
            "INSERT INTO embeddings (id, embedding) VALUES (1, $1)", std::slice::from_ref(&vector),
        ).unwrap();
        database.query_with_params(
            "CREATE (:Embedding {embedding: $vector})",
            &std::collections::BTreeMap::from([("vector".into(), vector)]),
        ).unwrap();
    }
    let mut graph = Graph::open(dir.graph(), AccessMode::ReadOnly, "test").unwrap();
    let expected = json!([1.25, -2.5, 0.1]);
    let sql = run(&mut graph, Language::Sql, "SELECT embedding FROM embeddings");
    assert_eq!(sql.rows, vec![vec![expected.clone()]]);
    let cypher = run(&mut graph, Language::Cypher, "MATCH (n:Embedding) RETURN n.embedding AS embedding, n");
    assert_eq!(cypher.rows[0][0], expected);
    assert_eq!(cypher.graph.unwrap().nodes[0].properties["embedding"], expected);
}

#[test]
fn temporal_properties_read_back_as_iso_strings_after_reopen() {
    let dir = TestDir::new();
    {
        let mut graph = Graph::create(dir.graph(), "test").unwrap();
        run(
            &mut graph,
            Language::Cypher,
            "CREATE (:Event {day: date('2026-10-30'), at: datetime('2026-10-30T12:34:56+01:00'), took: duration('PT5H')})",
        );
    }
    let mut graph = Graph::open(dir.graph(), AccessMode::ReadOnly, "test").unwrap();
    let result = run(&mut graph, Language::Cypher, "MATCH (e:Event) RETURN e.day AS day, e.at AS at, e.took AS took, e");
    assert_eq!(result.rows[0][..3], [json!("2026-10-30"), json!("2026-10-30T12:34:56+01:00"), json!("PT5H")]);
    assert_eq!(result.graph.unwrap().nodes[0].properties["day"], json!("2026-10-30"));
}

/// Since 0.25 SQL numbers are exact decimals; a page still needs numbers
/// to chart them.
#[test]
fn sql_decimals_come_back_as_numbers() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    run(&mut graph, Language::Sql, "CREATE TABLE price (id INT PRIMARY KEY, amount DECIMAL(10,2))");
    run(&mut graph, Language::Sql, "INSERT INTO price VALUES (1, 19.99), (2, 5.01)");
    let result = run(&mut graph, Language::Sql, "SELECT sum(amount) AS total, 1.5 AS literal FROM price");
    assert_eq!(result.rows, vec![vec![json!(25.0), json!(1.5)]]);
}

#[test]
fn a_shortest_path_comes_back_as_graph_elements() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    run(&mut graph, Language::Cypher, "CREATE (:Hop {name: 'a'})-[:NEXT]->(:Hop {name: 'b'})");
    run(&mut graph, Language::Cypher, "CREATE (:Hop {name: 'c'})");
    run(&mut graph, Language::Cypher, "MATCH (b:Hop {name: 'b'}), (c:Hop {name: 'c'}) CREATE (b)-[:NEXT]->(c)");

    let result = run(
        &mut graph,
        Language::Cypher,
        "MATCH p = shortestPath((a:Hop {name: 'a'})-[:NEXT*..5]->(c:Hop {name: 'c'})) RETURN p, length(p) AS hops",
    );
    assert_eq!(result.rows[0][1], json!(2));
    let data = result.graph.expect("the path's nodes and relationships");
    assert_eq!((data.nodes.len(), data.edges.len()), (3, 2));
    assert!(data.dangling_endpoints().is_empty());
}

/// A page or a read-only query must not be able to read files off the
/// person's disk: `LOAD CSV` stays off, and data comes in through sources.
#[test]
fn load_csv_cannot_read_local_files() {
    let dir = TestDir::new();
    let csv = dir.0.path().join("secret.csv");
    std::fs::write(&csv, "a,b\n1,2\n").unwrap();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    let params = Map::from_iter([("file".to_string(), json!(csv.to_str().unwrap()))]);
    let error = graph
        .run(Language::Cypher, "LOAD CSV WITH HEADERS FROM $file AS row RETURN row", &params, QueryOptions::default())
        .unwrap_err();
    assert!(error.message.contains("LOAD CSV is disabled"), "{}", error.message);
}

#[test]
fn read_row_ceiling_is_enforced_before_display_truncation() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    // Use bounded write batches so fixture creation does not hit the read cap.
    for start in (0..100_001).step_by(4096) {
        let items: Vec<_> = (start..(start + 4096).min(100_001)).map(|n| json!({"n": n})).collect();
        let params = Map::from_iter([("items".into(), json!(items))]);
        graph.run(
            Language::Cypher,
            "UNWIND $items AS item CREATE (:BudgetItem {n: item.n})",
            &params,
            QueryOptions::default(),
        ).unwrap();
    }
    let error = graph.run(
        Language::Cypher,
        "MATCH (n:BudgetItem) RETURN n.n AS value",
        &Map::new(),
        QueryOptions { max_rows: 2 },
    ).unwrap_err();
    assert_eq!(error.kind, "read_budget", "{error}");
    assert!(error.message.contains("100000"), "{error}");
}

/// What a read-write graph must still refuse through `run_read`. The first is
/// the statement that got past the keyword scanner: its `\'` hid the `SET`.
const WRITES: &[(Language, &str)] = &[
    (Language::Cypher, r"MATCH (n) WHERE n.name <> 'a\'b' SET n.pwned = 'x\''"),
    (Language::Cypher, "CREATE (:Host {name: 'b'})"),
    (Language::Cypher, "MERGE (:Host {name: 'c'})"),
    (Language::Cypher, "MATCH (n:Host) SET n.cpu = 1"),
    (Language::Cypher, "MATCH (n:Host) REMOVE n.name"),
    (Language::Cypher, "MATCH (n:Host) DETACH DELETE n"),
    (Language::Cypher, "CREATE INDEX ON :Host(name)"),
    (Language::Cypher, "CHECKPOINT"),
    (Language::Sql, "CREATE TABLE pwned (id INT)"),
    (Language::Sql, "INSERT INTO assets VALUES (2, 'x')"),
    (Language::Sql, "UPDATE assets SET name = 'x'"),
    (Language::Sql, "DELETE FROM assets"),
    (Language::Sql, "DROP TABLE assets"),
];

#[test]
fn run_read_refuses_every_write_on_a_graph_open_for_writing() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    run(&mut graph, Language::Cypher, "CREATE (:Host {name: 'a'})");
    run(&mut graph, Language::Sql, "CREATE TABLE assets (id INT, name TEXT)");
    run(&mut graph, Language::Sql, "INSERT INTO assets VALUES (1, 'one')");
    let state = |graph: &mut Graph| {
        let nodes = run(graph, Language::Cypher, "MATCH (n) RETURN n").rows;
        let rows = run(graph, Language::Sql, "SELECT id, name FROM assets").rows;
        let tables: Vec<String> = graph.schema().unwrap().tables.into_iter().map(|t| t.name).collect();
        (nodes, rows, tables)
    };
    let before = state(&mut graph);

    for (language, text) in WRITES {
        let refused = graph.run_read(*language, text, &Map::new(), QueryOptions::default());
        match refused {
            // HawDB has no REMOVE and no DROP TABLE: those fail to parse or plan.
            Err(error) if text.contains("REMOVE") || text.contains("DROP") => assert_ne!(error.kind, "engine", "{text}: {error:?}"),
            Err(error) => assert_eq!(error.kind, "read_only", "{text}: {error:?}"),
            Ok(result) => panic!("{text} ran: {result:?}"),
        }
        assert_eq!(state(&mut graph), before, "{text} changed the graph");
    }

    // Reads go through, and see what was written before them.
    let read = graph.run_read(Language::Cypher, "MATCH (n:Host) RETURN n.name AS name", &Map::new(), QueryOptions::default()).unwrap();
    assert_eq!(read.rows, vec![vec![json!("a")]]);
    let read = graph.run_read(Language::Sql, "SELECT name FROM assets WHERE id = $1", &Map::from_iter([("1".into(), json!(1))]), QueryOptions::default()).unwrap();
    assert_eq!(read.rows, vec![vec![json!("one")]]);
    run(&mut graph, Language::Cypher, "CREATE (:Host {name: 'z'})");
    let read = graph.run_read(Language::Cypher, "MATCH (n:Host) RETURN n.name AS name ORDER BY name", &Map::new(), QueryOptions::default()).unwrap();
    assert_eq!(read.rows, vec![vec![json!("a")], vec![json!("z")]]);
}

#[test]
fn text_that_is_not_ascii_is_a_query_like_any_other() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    run(&mut graph, Language::Cypher, "CREATE (:Host {name: '主机'})");
    // Each of these put a byte offset inside a character.
    for text in [
        "MATCH (n) WITH '中文' AS x RETURN x",
        "MATCH (n:Host) WHERE n.name = '主机' RETURN n.name AS 名字, '，' AS sep",
        "MATCH (n)\u{a0}RETURN n",
        "MATCH (n)\u{3000}RETURN n",
        "é",
    ] {
        for read_only in [false, true] {
            let outcome = if read_only {
                graph.run_read(Language::Cypher, text, &Map::new(), QueryOptions::default())
            } else {
                graph.run(Language::Cypher, text, &Map::new(), QueryOptions::default())
            };
            // An error is fine; a panic is not.
            let _ = outcome;
        }
    }
    let found = run(&mut graph, Language::Cypher, "MATCH (n:Host) WHERE n.name = '主机' RETURN n.name AS name");
    assert_eq!(found.rows, vec![vec![json!("主机")]]);
}

#[test]
fn hawdb_version_matches_locked_dependency() {
    assert_eq!(khonsu_core::HAWDB_VERSION, "0.54.0");
}

#[test]
fn graph_create_on_locked_dir_preserves_existing_files() {
    let dir = TestDir::new();
    let path = dir.graph();
    std::fs::create_dir_all(&path).unwrap();
    // Simulate another process holding the writer lock while initializing the directory.
    let lock = khonsu_core::lock::WriterLock::acquire(&path, "winner").unwrap();
    // Create a sentinel file inside after acquiring the lock (as the winner would).
    let sentinel = path.join("winner.marker");
    std::fs::write(&sentinel, "keep").unwrap();
    assert!(matches!(Graph::create(&path, "loser"), Err(OpenError::NotEmpty(_))));
    assert!(sentinel.is_file(), "Graph::create must never delete another process's files");

    // With only lock metadata, the concurrent creator must see the lock.
    std::fs::remove_file(&sentinel).unwrap();
    assert!(matches!(Graph::create(&path, "loser"), Err(OpenError::Locked(Some(owner))) if owner.program == "winner"));
    assert!(path.join(khonsu_core::lock::LOCK_FILE).is_file());
    drop(lock);
    // A retry may reuse the empty directory once the first creator is gone.
    Graph::create(&path, "retry").unwrap();
}

#[test]
fn read_only_graph_blocks_concurrent_writer() {
    let dir = TestDir::new();
    {
        let mut graph = Graph::create(dir.graph(), "setup").unwrap();
        run(&mut graph, Language::Cypher, "CREATE (:Host {name: 'a'})");
    }
    let reader = Graph::open(dir.graph(), AccessMode::ReadOnly, "reader").unwrap();
    assert!(matches!(Graph::open(dir.graph(), AccessMode::ReadWrite, "writer"), Err(OpenError::Locked(_))));
    drop(reader);
    Graph::open(dir.graph(), AccessMode::ReadWrite, "writer").unwrap();
}

#[test]
fn run_read_allows_sql_explain_without_read_only_misclassification() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    run(&mut graph, Language::Sql, "CREATE TABLE assets (id INT PRIMARY KEY, name TEXT)");
    let explained = graph
        .run_read(Language::Sql, "EXPLAIN SELECT name FROM assets", &Map::new(), QueryOptions::default())
        .unwrap();
    assert_eq!(explained.columns, ["plan"]);
    assert!(!explained.rows.is_empty());
}

#[test]
fn schema_totals_stay_aligned_after_deleting_all_records() {
    let dir = TestDir::new();
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    run(&mut graph, Language::Cypher, "CREATE (:Host {name: 'a'})-[:LINKS]->(:Host {name: 'b'})");
    let before = graph.schema().unwrap();
    assert_eq!((before.node_count, before.relationship_count), (2, 1));
    run(&mut graph, Language::Cypher, "MATCH (n:Host) DETACH DELETE n");
    let after = graph.schema().unwrap();
    assert!(after.labels.is_empty(), "{after:?}");
    assert!(after.relationship_types.is_empty(), "{after:?}");
    assert_eq!((after.node_count, after.relationship_count), (0, 0), "{after:?}");
}

/// HawDB 0.46 changed the storage format and reads no graph from before it. Such a graph is named as old,
/// for a rebuild to take, and not a byte of it changes: it is all there is until the rebuild is done.
#[test]
fn graphs_from_before_the_current_format_are_refused_and_left_alone() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../khonsu-cli/tests/fixtures");
    for version in ["0.34.0", "0.39.0", "0.41.0"] {
        let zip_path = fixtures.join(format!("graph-hawdb-{version}.zip"));
        let dir = TestDir::new();
        let db = dir.0.path().join("old");
        zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap().extract(&db).unwrap();
        let before = files_in(&db);
        for mode in [AccessMode::ReadOnly, AccessMode::ReadWrite] {
            assert!(matches!(Graph::open(&db, mode, "test"), Err(OpenError::OldFormat(_))), "{version} {mode:?}");
        }
        // All that is added is empty lock files, the engine's and ours.
        let mut after = files_in(&db);
        after.retain(|name, bytes| before.contains_key(name) || !(bytes.is_empty() && name.extension().is_some_and(|ext| ext == "lock")));
        assert!(after == before, "{version}: a file changed");
    }
}

fn files_in(dir: &std::path::Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut found = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_in(&path));
        } else {
            found.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    found
}
