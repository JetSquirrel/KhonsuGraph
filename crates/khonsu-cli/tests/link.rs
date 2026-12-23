//! `khonsu graph link`: two sources that report one address, linked by a rule
//! that outlives syncs and rebuilds (`docs/record-links.md`).

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// The folder Cargo put the CSV plugin in.
fn csv_plugin() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let output = Command::new(env!("CARGO")).args(["build", "-q", "-p", "khonsu-plugin-csv", "--message-format=json"]).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let exe = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|message| message["target"]["name"] == "khonsu-plugin-csv")
            .find_map(|message| message["executable"].as_str().map(PathBuf::from))
            .expect("cargo reports the CSV plugin");
        exe.parent().unwrap().to_path_buf()
    })
}

struct Env {
    dir: tempfile::TempDir,
}

/// What `victim` reports of its own address.
const VICTIM: &str = "ip:7,IP,10.0.0.7\nip:lo,IP,::1\n";

impl Env {
    /// `attacker` saw a process connect to 10.0.0.7, `victim` is the host with
    /// that address, and `other` has the address on another network. All three
    /// have a loopback.
    fn new() -> Self {
        let base = std::env::var_os("KHONSU_TEST_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&base).unwrap();
        let env = Self { dir: tempfile::tempdir_in(base).unwrap() };
        env.ok(&["graph", "init", &env.db()]);
        env.write("attacker", "proc,Process,grunt.exe\nip:7,IP,10.0.0.7\nip:lo,IP,0:0:0:0:0:0:0:1\n", "e1,proc,ip:7,CONNECTED_TO\n");
        env.write("victim", &format!("host,Host,web\n{VICTIM}"), "e1,ip:7,host,ADDRESS_OF\n");
        env.write("other", "ip:7,IP,10.0.0.7\nip:lo,IP,::1\n", "");
        for source in ["attacker", "victim", "other"] {
            let file = |name: &str| env.dir.path().join(source).join(name).to_string_lossy().replace('\\', "/");
            let nodes = json!([{"path": file("nodes.csv"), "label_column": "label", "id_column": "id"}]);
            let edges = json!([{"path": file("edges.csv"), "type_column": "type", "source_column": "source", "target_column": "target", "id_column": "id"}]);
            env.ok(&["source", "add", "--db", &env.db(), "--plugin", "csv", "--name", source, "-c", &format!("nodes={nodes}"), "-c", &format!("edges={edges}")]);
            env.sync(source);
        }
        env
    }

    fn db(&self) -> String {
        self.dir.path().join("graph").to_string_lossy().into_owned()
    }

    fn write(&self, source: &str, nodes: &str, edges: &str) {
        let dir = self.dir.path().join(source);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("nodes.csv"), format!("id,label,name\n{nodes}")).unwrap();
        std::fs::write(dir.join("edges.csv"), format!("id,source,target,type\n{edges}")).unwrap();
    }

    fn rule(&self, rule: Value) -> String {
        let path = self.dir.path().join("rule.json");
        std::fs::write(&path, rule.to_string()).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn same_ip(&self) -> String {
        self.rule(json!({
            "id": "same-ip",
            "from": {"label": "IP", "property": "name"},
            "to": {"label": "IP", "property": "name"},
            "compare": "ip",
            "sources": ["attacker", "victim"],
        }))
    }

    fn khonsu(&self, args: &[&str]) -> (i32, Value) {
        let output = Command::new(env!("CARGO_BIN_EXE_khonsu"))
            .args(args)
            .env("KHONSU_CONFIG_DIR", self.dir.path().join("config"))
            .env("KHONSU_TEST_SECRETS", self.dir.path().join("secrets.json"))
            .env("KHONSU_PLUGIN_PATH", csv_plugin())
            .env_remove("KHONSU_DB")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let json = serde_json::from_str(stdout.trim()).unwrap_or_else(|e| panic!("{args:?}: {e}: {stdout}\n{}", String::from_utf8_lossy(&output.stderr)));
        (output.status.code().unwrap_or(-1), json)
    }

    fn ok(&self, args: &[&str]) -> Value {
        let (code, out) = self.khonsu(args);
        assert_eq!(code, 0, "{args:?}: {out}");
        out
    }

    fn sync(&self, source: &str) -> Value {
        self.ok(&["plugin", "sync", "--source", source, "--quiet"])
    }

    fn rows(&self, cypher: &str) -> Value {
        self.ok(&["query", "-d", &self.db(), "--cypher", cypher])["rows"].clone()
    }

    fn links(&self) -> i64 {
        self.rows("MATCH (a:IP)-[r:SAME_AS]->(b:IP) RETURN count(r) AS n")[0][0].as_i64().unwrap()
    }

    /// The hops from the process to the host, along the arrows.
    fn path(&self) -> Vec<String> {
        let db = self.db();
        let out = self.ok(&["graph", "explore", "-d", &db, "--from", "attacker/proc", "--to", "victim/host"]);
        assert_eq!(out["path"]["found"], !out["path"]["hops"].as_array().unwrap().is_empty());
        out["path"]["hops"].as_array().unwrap().iter().map(|hop| hop["text"].as_str().unwrap().to_string()).collect()
    }
}

#[test]
fn a_rule_joins_two_sources_and_says_why() {
    let env = Env::new();
    let db = env.db();
    assert_eq!(env.path(), [""; 0]);

    let rule = env.same_ip();
    let preview = env.ok(&["graph", "link", "preview", "-d", &db, "--file", &rule]);
    assert_eq!(preview["preview"]["links"], 1, "{preview}");
    assert_eq!(preview["preview"]["skipped"], json!({"local_address": 2}));
    assert_eq!(env.links(), 0, "a preview writes nothing");

    let added = env.ok(&["graph", "link", "add", "-d", &db, "--file", &rule]);
    assert_eq!(added["links"][0]["written"], 1, "{added}");
    // Not the loopbacks, nor the third source, which the rule doesn't name.
    assert_eq!(
        env.rows("MATCH (a:IP)-[r:SAME_AS]->(b:IP) RETURN a.khonsu_id, b.khonsu_id, r.evidence, r.confidence"),
        json!([["attacker/ip:7", "victim/ip:7", "name = 10.0.0.7 in attacker and victim", "inferred"]])
    );
    assert_eq!(env.path(), ["grunt.exe -[CONNECTED_TO]-> 10.0.0.7", "10.0.0.7 -[SAME_AS]-> 10.0.0.7", "10.0.0.7 -[ADDRESS_OF]-> web"]);

    let id = "link:same-ip/attacker/ip:7~victim/ip:7";
    let evidence = env.ok(&["graph", "evidence", "-d", &db, "--rel", id]);
    let record = &evidence["evidence"][0];
    assert_eq!(record["assertion"], "derived", "{evidence}");
    assert!(record["rule_id"].to_string().contains("same-ip"), "{evidence}");
}

#[test]
fn links_come_back_with_the_records_and_an_idle_sync_writes_none() {
    let env = Env::new();
    env.ok(&["graph", "link", "add", "-d", &env.db(), "--file", &env.same_ip()]);

    let idle = env.sync("victim");
    assert_eq!((&idle["links"][0]["links"], &idle["links"][0]["written"], &idle["links"][0]["removed"]), (&json!(1), &json!(0), &json!(0)), "{idle}");

    env.write("victim", "host,Host,web\nip:lo,IP,::1\n", "");
    env.sync("victim");
    assert_eq!(env.links(), 0);
    env.write("victim", &format!("host,Host,web\n{VICTIM}"), "e1,ip:7,host,ADDRESS_OF\n");
    env.sync("victim");
    assert_eq!(env.links(), 1);

    // The address moves to another value: the old link no longer follows.
    env.write("victim", "host,Host,web\nip:7,IP,10.0.0.8\n", "e1,ip:7,host,ADDRESS_OF\n");
    let moved = env.sync("victim");
    assert_eq!(moved["links"][0]["removed"], 1, "{moved}");
    assert_eq!(env.links(), 0);
}

#[test]
fn a_graph_made_again_gets_its_links_back() {
    let env = Env::new();
    env.ok(&["graph", "link", "add", "-d", &env.db(), "--file", &env.same_ip()]);
    // What `graph rebuild` does once it has moved an old graph aside.
    std::fs::remove_dir_all(env.db()).unwrap();
    env.ok(&["graph", "init", &env.db()]);
    env.sync("attacker");
    assert_eq!(env.links(), 0);
    env.sync("victim");
    assert_eq!(env.links(), 1);
}

#[test]
fn removing_a_rule_takes_its_links_and_nothing_else() {
    let env = Env::new();
    let db = env.db();
    env.ok(&["graph", "link", "add", "-d", &db, "--file", &env.same_ip()]);
    let by_hand = "MATCH (a:IP {khonsu_id: 'attacker/ip:7'}), (b:IP {khonsu_id: 'other/ip:7'}) CREATE (a)-[:SAME_AS]->(b)";
    env.ok(&["query", "-d", &db, "--write", "--cypher", by_hand]);

    let (code, again) = env.khonsu(&["graph", "link", "add", "-d", &db, "--file", &env.same_ip()]);
    assert_eq!((code, &again["error"]["kind"]), (1, &json!("exists")));
    env.sync("victim");
    assert_eq!(env.links(), 2);

    env.ok(&["graph", "link", "remove", "same-ip", "-d", &db]);
    assert_eq!(env.rows("MATCH (a:IP)-[r:SAME_AS]->(b:IP) RETURN b.khonsu_id"), json!([["other/ip:7"]]));
    assert_eq!(env.ok(&["graph", "link", "list", "-d", &db])["rules"], json!([]));
    assert_eq!(env.khonsu(&["graph", "link", "remove", "same-ip", "-d", &db]).1["error"]["kind"], "not_found");
}

#[test]
fn a_changed_rule_replaces_its_links() {
    let env = Env::new();
    let db = env.db();
    env.ok(&["graph", "link", "add", "-d", &db, "--file", &env.same_ip()]);
    let renamed = env.rule(json!({
        "id": "same-ip",
        "from": {"label": "IP", "property": "name"},
        "to": {"label": "IP", "property": "name"},
        "relationship": "SEEN_AS",
        "compare": "ip",
        "sources": ["attacker", "victim", "other"],
    }));
    let changed = env.ok(&["graph", "link", "add", "--force", "-d", &db, "--file", &renamed]);
    assert_eq!((&changed["links"][0]["written"], &changed["links"][0]["removed"]), (&json!(3), &json!(1)), "{changed}");
    assert_eq!(env.links(), 0);
    assert_eq!(env.rows("MATCH (a:IP)-[r:SEEN_AS]->(b:IP) RETURN count(r) AS n"), json!([[3]]));
}

#[test]
fn a_value_too_many_records_share_links_nothing() {
    let env = Env::new();
    let many: String = (0..25).map(|i| format!("ip:{i},IP,10.0.0.7\n")).collect();
    env.write("attacker", &many, "");
    env.sync("attacker");
    let preview = env.ok(&["graph", "link", "preview", "-d", &env.db(), "--file", &env.same_ip()]);
    assert_eq!(preview["preview"]["links"], 0, "{preview}");
    assert_eq!(preview["preview"]["skipped"]["shared_by_too_many"], 1);
}

#[test]
fn two_labels_can_be_linked_and_a_rule_must_name_the_graphs_sources() {
    let env = Env::new();
    let db = env.db();
    let mut rule = json!({
        "id": "host-by-name",
        "from": {"label": "Process", "property": "name"},
        "to": {"label": "Host", "property": "name"},
        "relationship": "NAMED_AS",
        "compare": "ignore_case",
        "sources": ["attacker", "victim"],
    });
    env.write("attacker", "proc,Process,WEB\n", "");
    env.sync("attacker");
    env.ok(&["graph", "link", "add", "-d", &db, "--file", &env.rule(rule.clone())]);
    assert_eq!(env.rows("MATCH (a:Process)-[r:NAMED_AS]->(b:Host) RETURN r.evidence"), json!([["name = web in attacker and victim"]]));

    rule["sources"] = json!(["attacker", "nobody"]);
    let (code, refused) = env.khonsu(&["graph", "link", "preview", "-d", &db, "--file", &env.rule(rule)]);
    assert_eq!((code, &refused["error"]["kind"]), (1, &json!("rule")));
    assert!(refused["error"]["message"].as_str().unwrap().contains("attacker, victim, other"), "{refused}");
}

#[test]
fn walks_against_the_arrow_analysis_and_snapshots_know_a_link() {
    let env = Env::new();
    let db = env.db();
    let file = |name: &str| env.dir.path().join(name).to_string_lossy().into_owned();
    let degree = || env.ok(&["graph", "analyze", "degree", "-d", &db]);
    let before = degree();
    env.ok(&["graph", "snapshot", "save", &file("before.json"), "-d", &db]);
    env.ok(&["graph", "link", "add", "-d", &db, "--file", &env.same_ip()]);

    // Stored attacker -> victim, and walked the other way too.
    let from_victim = env.ok(&["graph", "explore", "-d", &db, "--from", "victim/ip:7", "--to", "attacker/ip:7", "--max-hops", "1"]);
    assert_eq!(from_victim["path"]["found"], true, "{from_victim}");
    let only = env.ok(&["graph", "explore", "-d", &db, "--from", "victim/ip:7", "--type", "ADDRESS_OF"]);
    assert_eq!(only["hops"].as_array().unwrap().len(), 1, "a type filter still holds: {only}");

    let without_time = |mut out: Value| {
        out.as_object_mut().unwrap().retain(|key, _| !key.ends_with("_ms"));
        out
    };
    assert_eq!(without_time(before), without_time(degree()), "a link is not counted as a relationship");

    env.ok(&["graph", "snapshot", "save", &file("after.json"), "-d", &db]);
    let diff = env.ok(&["graph", "snapshot", "diff", &file("before.json"), &file("after.json")]);
    assert_eq!(diff["relationship_counts"], json!({"added": 0, "removed": 0, "not_seen": 0, "changed": 0}), "{diff}");
    assert!(diff["warnings"].to_string().contains("Links made by rules"), "{diff}");
}
