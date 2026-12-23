//! Makes the small graph the window's tests open (`app/test.sh`): `test_graph <directory>`.

use khonsu_core::{Graph, Language, QueryOptions};
use serde_json::Map;

const STATEMENTS: &[&str] = &[
    "CREATE (:Person {name: 'Ada', city: 'London', community: 1})",
    "CREATE (:Person {name: 'Grace', city: 'New York', community: 1})",
    "CREATE (:Person {name: 'Linus', city: 'Helsinki', community: 2})",
    "CREATE (:Company {name: 'Acme', founded: 1999})",
    "CREATE (:Company {name: 'Globex', founded: 2008})",
    "MATCH (p:Person {name: 'Ada'}), (c:Company {name: 'Acme'}) CREATE (p)-[:WORKS_AT {since: 2015}]->(c)",
    "MATCH (p:Person {name: 'Grace'}), (c:Company {name: 'Acme'}) CREATE (p)-[:WORKS_AT {since: 2018}]->(c)",
    "MATCH (p:Person {name: 'Linus'}), (c:Company {name: 'Globex'}) CREATE (p)-[:WORKS_AT {since: 2020}]->(c)",
    "MATCH (a:Person {name: 'Ada'}), (b:Person {name: 'Grace'}) CREATE (a)-[:KNOWS]->(b)",
    "MATCH (a:Person {name: 'Grace'}), (b:Person {name: 'Linus'}) CREATE (a)-[:KNOWS]->(b)",
];

fn main() {
    let path = std::env::args().nth(1).expect("usage: test_graph <directory>");
    let mut graph = Graph::create(std::path::Path::new(&path), "test_graph").expect("the graph is created");
    for statement in STATEMENTS {
        graph
            .run(Language::Cypher, statement, &Map::new(), QueryOptions { max_rows: 10 })
            .unwrap_or_else(|error| panic!("{statement}: {}", error.message));
    }
}
