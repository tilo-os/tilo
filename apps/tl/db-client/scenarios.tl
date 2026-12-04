/// A connected PostgreSQL database with tables, saved queries, and a query result.
scenario "a connected database" {
    let db = root Database
    let prod = db.connections.insert(
        Connection(
            name: "Analytics DB",
            engine: .postgres,
            host: "db.internal.tilo.so",
            port: 5432,
            database: "analytics",
            user: "analyst",
        ),
    )
    db.connections.insert(
        Connection(name: "Local SQLite", engine: .sqlite, file_path: "/var/data/app.sqlite"),
    )
    db.queries.insert(
        SavedQuery(
            name: "Active workspaces",
            sql: "SELECT id, name, members, created_at\nFROM workspaces\nWHERE active = true\nORDER BY members DESC\nLIMIT 25;",
        ),
    )
    db.sql = "SELECT id, name, members, plan\nFROM workspaces\nWHERE active = true\nORDER BY members DESC\nLIMIT 25;"
    let s = db.sessions.insert(
        Session(
            open: prod.id,
            name: "Analytics DB",
            connected: true,
            handle: 1,
            tab: .query,
            schemas: ["public"],
            selected_schema: "public",
            selected_table: "workspaces",
            status: "4 rows in 12.4 ms",
        ),
    )
    s.tables.insert(
        TableInfo(schema: "public", name: "workspaces", kind: "table", row_count: .some(148)),
    )
    s.tables.insert(
        TableInfo(schema: "public", name: "members", kind: "table", row_count: .some(912)),
    )
    s.tables.insert(TableInfo(schema: "public", name: "sessions", kind: "view"))
    s.catalog_columns.insert(
        ColumnInfo(
            schema: "public",
            table: "workspaces",
            name: "id",
            decl_type: "bigint",
            nullable: false,
            primary_key: true,
        ),
    )
    s.catalog_columns.insert(
        ColumnInfo(
            schema: "public",
            table: "workspaces",
            name: "name",
            decl_type: "text",
            nullable: false,
        ),
    )
    s.catalog_columns.insert(
        ColumnInfo(
            schema: "public",
            table: "workspaces",
            name: "members",
            decl_type: "integer",
            nullable: false,
        ),
    )
    s.catalog_columns.insert(
        ColumnInfo(
            schema: "public",
            table: "workspaces",
            name: "plan",
            decl_type: "text",
            nullable: true,
        ),
    )
    s.queries.insert(
        Outcome(
            columns: ["id", "name", "members", "plan"],
            numeric: [true, false, true, false],
            is_select: true,
            elapsed_ms: 12.4,
            summary: "4 rows in 12.4 ms",
        ),
    )
    s.result_rows.insert(
        Row(cells: ["101", "Core Platform", "24", "team"], nulls: [false, false, false, false]),
    )
    s.result_rows.insert(
        Row(cells: ["104", "Design Systems", "18", "team"], nulls: [false, false, false, false]),
    )
    s.result_rows.insert(
        Row(cells: ["109", "Field Notes", "6", ""], nulls: [false, false, false, true]),
    )
    s.result_rows.insert(
        Row(cells: ["112", "Mobile QA", "11", "starter"], nulls: [false, false, false, false]),
    )
}
