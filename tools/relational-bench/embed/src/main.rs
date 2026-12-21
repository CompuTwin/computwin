fn main() {
    #[cfg(feature = "sqlite")]
    {
        let con = rusqlite::Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE t(a INTEGER); INSERT INTO t VALUES (1),(2);").unwrap();
        let n: i64 = con.query_row("SELECT sum(a) FROM t", [], |r| r.get(0)).unwrap();
        println!("sqlite {n}");
    }
    #[cfg(feature = "duckdb")]
    {
        let con = duckdb::Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE t(a INTEGER); INSERT INTO t VALUES (1),(2);").unwrap();
        let n: i64 = con.query_row("SELECT sum(a) FROM t", [], |r| r.get(0)).unwrap();
        println!("duckdb {n}");
    }
    #[cfg(not(any(feature = "sqlite", feature = "duckdb")))]
    println!("baseline");
}
