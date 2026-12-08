//! A portable copy of a Control Plane database: every table's rows as JSON lines.
//!
//! An export reads one consistent snapshot, so it can run while the Control Plane writes. An
//! import loads it into an empty SQLite or PostgreSQL database, whichever kind the export came
//! from. Both ends need this release's schema version: the rows are copied exactly, derived rows
//! included, so the import turns off the tables' triggers and checks foreign keys only once every
//! row is in.
//!
//! The file starts with a header line, then for each table a line naming its columns followed by
//! one line per row, and ends with a line that counts what came before, which catches a
//! truncated file.

use std::io::{BufRead, Write};
use std::str::FromStr;

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use serde_json::{Value as Json, json};
use sqlx::postgres::PgConnection;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{Connection, Row};
use tokio_stream::StreamExt;

use crate::store::SCHEMA_VERSION;

const FORMAT: &str = "supertag-export";
const FORMAT_VERSION: i64 = 1;
const SCHEMA_TABLE: &str = "supertag_v2_schema";
/// SQLite's full-text index of traces: an FTS5 table and the tables FTS5 keeps behind it. It
/// is derived from `supertag_v2_trace_steps`, which is copied, and PostgreSQL has an index in
/// its place, so an export leaves it out and an import builds it again.
const SQLITE_TRACE_SEARCH: &str = "supertag_v2_trace_search";
/// A batch's bound parameters, under SQLite's 32,766 and PostgreSQL's 65,535.
const MAX_PARAMETERS: usize = 30_000;
/// A batch's approximate size, since Session snapshots run to megabytes.
const MAX_BATCH_BYTES: usize = 8 << 20;

/// What an export or import copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub schema_version: i64,
    pub tables: usize,
    pub rows: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Integer,
    Integer4,
    Integer2,
    Real,
    Real4,
    Text,
    Blob,
}

impl Kind {
    /// The kind the file records, the same on both databases.
    fn class(self) -> &'static str {
        match self {
            Kind::Integer | Kind::Integer4 | Kind::Integer2 => "integer",
            Kind::Real | Kind::Real4 => "real",
            Kind::Text => "text",
            Kind::Blob => "blob",
        }
    }

    fn sqlite(declared: &str) -> Result<Self> {
        let declared = declared.to_ascii_uppercase();
        Ok(if declared.contains("INT") {
            Kind::Integer
        } else if declared.contains("TEXT") || declared.contains("CHAR") {
            Kind::Text
        } else if declared.contains("BLOB") {
            Kind::Blob
        } else if declared.contains("REAL") || declared.contains("DOUB") {
            Kind::Real
        } else {
            bail!("unsupported SQLite column type {declared:?}")
        })
    }

    fn postgres(data_type: &str) -> Result<Self> {
        Ok(match data_type {
            "bigint" => Kind::Integer,
            "integer" => Kind::Integer4,
            "smallint" => Kind::Integer2,
            "text" | "character varying" => Kind::Text,
            "bytea" => Kind::Blob,
            "double precision" => Kind::Real,
            "real" => Kind::Real4,
            other => bail!("unsupported PostgreSQL column type {other:?}"),
        })
    }
}

struct Column {
    name: String,
    kind: Kind,
}

struct Table {
    name: String,
    columns: Vec<Column>,
}

enum Database {
    Sqlite(SqliteConnection),
    Postgres(PgConnection),
}

fn quote(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn postgres_url(url: &str) -> bool {
    url.starts_with("postgres:") || url.starts_with("postgresql:")
}

async fn connect(url: &str, read_only: bool) -> Result<Database> {
    if url.starts_with("sqlite:") {
        // Foreign keys are checked once, after every row is in.
        let options = SqliteConnectOptions::from_str(url)
            .context("invalid SQLite database URL")?
            .read_only(read_only)
            .foreign_keys(false);
        Ok(Database::Sqlite(
            SqliteConnection::connect_with(&options).await?,
        ))
    } else if postgres_url(url) {
        Ok(Database::Postgres(PgConnection::connect(url).await?))
    } else {
        bail!("expected a SQLite or PostgreSQL database URL")
    }
}

impl Database {
    fn kind(&self) -> &'static str {
        match self {
            Database::Sqlite(_) => "sqlite",
            Database::Postgres(_) => "postgresql",
        }
    }

    async fn execute(&mut self, sql: &str) -> Result<()> {
        match self {
            Database::Sqlite(connection) => {
                sqlx::raw_sql(sql).execute(&mut *connection).await?;
            }
            Database::Postgres(connection) => {
                sqlx::raw_sql(sql).execute(&mut *connection).await?;
            }
        }
        Ok(())
    }

    /// SuperTag's tables, without the schema marker, in name order.
    async fn tables(&mut self) -> Result<Vec<Table>> {
        let names: Vec<String> = match self {
            Database::Sqlite(connection) => sqlx::query_scalar(
                "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name",
            )
            .fetch_all(&mut *connection)
            .await?,
            Database::Postgres(connection) => sqlx::query_scalar(
                "SELECT CAST(table_name AS TEXT) FROM information_schema.tables WHERE table_schema = current_schema() AND table_type = 'BASE TABLE' ORDER BY 1",
            )
            .fetch_all(&mut *connection)
            .await?,
        };
        let mut tables = Vec::new();
        for name in names.into_iter().filter(|name| {
            name != SCHEMA_TABLE
                && name
                    .strip_prefix(SQLITE_TRACE_SEARCH)
                    .is_none_or(|rest| !rest.is_empty() && !rest.starts_with('_'))
        }) {
            ensure!(
                name.starts_with("supertag_v2_"),
                "the database holds a table SuperTag does not own: {name}"
            );
            let columns = match self {
                Database::Sqlite(connection) => {
                    let rows: Vec<(String, String)> =
                        sqlx::query_as("SELECT name, type FROM pragma_table_info(?) ORDER BY cid")
                            .bind(&name)
                            .fetch_all(&mut *connection)
                            .await?;
                    rows.into_iter()
                        .map(|(column, declared)| {
                            Ok(Column {
                                kind: Kind::sqlite(&declared)
                                    .with_context(|| format!("{name}.{column}"))?,
                                name: column,
                            })
                        })
                        .collect::<Result<Vec<_>>>()?
                }
                Database::Postgres(connection) => {
                    let rows: Vec<(String, String)> = sqlx::query_as(
                        "SELECT CAST(column_name AS TEXT), CAST(data_type AS TEXT) FROM information_schema.columns WHERE table_schema = current_schema() AND table_name = $1 ORDER BY ordinal_position",
                    )
                    .bind(&name)
                    .fetch_all(&mut *connection)
                    .await?;
                    rows.into_iter()
                        .map(|(column, data_type)| {
                            Ok(Column {
                                kind: Kind::postgres(&data_type)
                                    .with_context(|| format!("{name}.{column}"))?,
                                name: column,
                            })
                        })
                        .collect::<Result<Vec<_>>>()?
                }
            };
            tables.push(Table { name, columns });
        }
        Ok(tables)
    }

    async fn schema_version(&mut self) -> Result<i64> {
        let sql = format!("SELECT version FROM {SCHEMA_TABLE}");
        let versions: Vec<i64> = match self {
            Database::Sqlite(connection) => {
                sqlx::query_scalar(&sql).fetch_all(&mut *connection).await?
            }
            Database::Postgres(connection) => {
                sqlx::query_scalar(&sql).fetch_all(&mut *connection).await?
            }
        };
        match versions.as_slice() {
            [version] => Ok(*version),
            _ => bail!("the database has no single schema version"),
        }
    }
}

fn blob(bytes: Vec<u8>) -> Json {
    Json::String(base64::engine::general_purpose::STANDARD.encode(bytes))
}

macro_rules! cell {
    ($row:expr, $index:expr, $kind:expr) => {
        match $kind {
            Kind::Integer => $row.try_get::<Option<i64>, _>($index)?.map(Json::from),
            Kind::Integer4 => $row.try_get::<Option<i32>, _>($index)?.map(Json::from),
            Kind::Integer2 => $row.try_get::<Option<i16>, _>($index)?.map(Json::from),
            Kind::Real => $row.try_get::<Option<f64>, _>($index)?.map(Json::from),
            Kind::Real4 => $row
                .try_get::<Option<f32>, _>($index)?
                .map(|value| Json::from(f64::from(value))),
            Kind::Text => $row.try_get::<Option<String>, _>($index)?.map(Json::from),
            Kind::Blob => $row.try_get::<Option<Vec<u8>>, _>($index)?.map(blob),
        }
        .unwrap_or(Json::Null)
    };
}

fn line(out: &mut impl Write, value: &Json) -> Result<()> {
    serde_json::to_writer(&mut *out, value)?;
    out.write_all(b"\n")?;
    Ok(())
}

/// Writes every row of the database at `url` to `out`, read in one snapshot.
pub async fn export(url: &str, out: &mut impl Write) -> Result<Summary> {
    let mut database = connect(url, true).await?;
    // SQLite pins its snapshot at the first read after BEGIN; PostgreSQL at the first query.
    match &database {
        Database::Sqlite(_) => database.execute("BEGIN").await?,
        Database::Postgres(_) => {
            database
                .execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
                .await?;
        }
    }
    let version = database.schema_version().await?;
    ensure!(
        version <= SCHEMA_VERSION,
        "the database's schema version {version} is newer than this release's ({SCHEMA_VERSION}): export it with the release that migrated it"
    );
    ensure!(
        version == SCHEMA_VERSION,
        "the database's schema version {version} is older than this release's ({SCHEMA_VERSION}): start SuperTag {} on it first, which migrates it, then export it",
        supertag_protocol::negotiation::build_version()
    );
    let tables = database.tables().await?;
    line(
        out,
        &json!({
            "format": FORMAT,
            "version": FORMAT_VERSION,
            "release": supertag_protocol::negotiation::build_version(),
            "schema_version": version,
            "database": database.kind(),
        }),
    )?;
    let mut total = 0u64;
    for table in &tables {
        line(
            out,
            &json!({
                "table": table.name,
                "columns": table.columns.iter().map(|column| json!([column.name, column.kind.class()])).collect::<Vec<_>>(),
            }),
        )?;
        let names = table
            .columns
            .iter()
            .map(|column| quote(&column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("SELECT {names} FROM {}", quote(&table.name));
        match &mut database {
            Database::Sqlite(connection) => {
                let mut rows = sqlx::query(&sql).fetch(&mut *connection);
                while let Some(row) = rows.next().await {
                    let row = row?;
                    let mut cells = Vec::with_capacity(table.columns.len());
                    for (index, column) in table.columns.iter().enumerate() {
                        cells.push(cell!(row, index, column.kind));
                    }
                    line(out, &Json::Array(cells))?;
                    total += 1;
                }
            }
            Database::Postgres(connection) => {
                let mut rows = sqlx::query(&sql).fetch(&mut *connection);
                while let Some(row) = rows.next().await {
                    let row = row?;
                    let mut cells = Vec::with_capacity(table.columns.len());
                    for (index, column) in table.columns.iter().enumerate() {
                        cells.push(cell!(row, index, column.kind));
                    }
                    line(out, &Json::Array(cells))?;
                    total += 1;
                }
            }
        }
    }
    line(
        out,
        &json!({"end": {"tables": tables.len(), "rows": total}}),
    )?;
    out.flush()?;
    database.execute("ROLLBACK").await?;
    Ok(Summary {
        schema_version: version,
        tables: tables.len(),
        rows: total,
    })
}

/// True when the database at `url` holds no tables, or, for SQLite, does not exist yet.
async fn is_empty(url: &str) -> Result<bool> {
    if url.starts_with("sqlite:") {
        let options = SqliteConnectOptions::from_str(url).context("invalid SQLite database URL")?;
        let path = options.get_filename();
        if !path.exists() || std::fs::metadata(path)?.len() == 0 {
            return Ok(true);
        }
    }
    let mut database = connect(url, true).await?;
    let any: Option<i64> = match &mut database {
        Database::Sqlite(connection) => {
            sqlx::query_scalar("SELECT 1 FROM sqlite_schema WHERE type = 'table' LIMIT 1")
                .fetch_optional(&mut *connection)
                .await?
        }
        Database::Postgres(connection) => {
            sqlx::query_scalar("SELECT CAST(1 AS BIGINT) FROM information_schema.tables WHERE table_schema = current_schema() LIMIT 1")
                .fetch_optional(&mut *connection)
                .await?
        }
    };
    Ok(any.is_none())
}

fn read_line(lines: &mut impl Iterator<Item = std::io::Result<String>>) -> Result<Json> {
    let text = lines
        .next()
        .context("the export ends early: it is missing its last line")??;
    serde_json::from_str(&text).context("the export holds a line that is not JSON")
}

/// One target column's value from the file.
enum Value {
    Null(Kind),
    Integer(i64),
    Integer4(i32),
    Integer2(i16),
    Real(f64),
    Real4(f32),
    Text(String),
    Blob(Vec<u8>),
}

fn value(kind: Kind, cell: Json) -> Result<Value> {
    Ok(match (kind, cell) {
        (kind, Json::Null) => Value::Null(kind),
        (Kind::Integer, Json::Number(number)) => {
            Value::Integer(number.as_i64().context("integer out of range")?)
        }
        (Kind::Integer4, Json::Number(number)) => Value::Integer4(i32::try_from(
            number.as_i64().context("integer out of range")?,
        )?),
        (Kind::Integer2, Json::Number(number)) => Value::Integer2(i16::try_from(
            number.as_i64().context("integer out of range")?,
        )?),
        (Kind::Real, Json::Number(number)) => Value::Real(number.as_f64().context("not a number")?),
        #[allow(clippy::cast_possible_truncation)]
        (Kind::Real4, Json::Number(number)) => {
            Value::Real4(number.as_f64().context("not a number")? as f32)
        }
        (Kind::Text, Json::String(text)) => Value::Text(text),
        (Kind::Blob, Json::String(text)) => Value::Blob(
            base64::engine::general_purpose::STANDARD
                .decode(text)
                .context("a blob is not base64")?,
        ),
        (kind, cell) => bail!("expected {} but found {cell}", kind.class()),
    })
}

fn size(value: &Value) -> usize {
    match value {
        Value::Text(text) => text.len(),
        Value::Blob(bytes) => bytes.len(),
        _ => 8,
    }
}

macro_rules! flush {
    ($database:ty, $connection:expr, $table:expr, $columns:expr, $rows:expr) => {{
        let mut builder = sqlx::QueryBuilder::<$database>::new(format!(
            "INSERT INTO {} ({}) ",
            quote(&$table.name),
            $columns
                .iter()
                .map(|column: &&Column| quote(&column.name))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        builder.push_values($rows.drain(..), |mut separated, row: Vec<Value>| {
            for value in row {
                match value {
                    Value::Null(Kind::Integer) => separated.push_bind(None::<i64>),
                    Value::Null(Kind::Integer4) => separated.push_bind(None::<i32>),
                    Value::Null(Kind::Integer2) => separated.push_bind(None::<i16>),
                    Value::Null(Kind::Real) => separated.push_bind(None::<f64>),
                    Value::Null(Kind::Real4) => separated.push_bind(None::<f32>),
                    Value::Null(Kind::Text) => separated.push_bind(None::<String>),
                    Value::Null(Kind::Blob) => separated.push_bind(None::<Vec<u8>>),
                    Value::Integer(value) => separated.push_bind(value),
                    Value::Integer4(value) => separated.push_bind(value),
                    Value::Integer2(value) => separated.push_bind(value),
                    Value::Real(value) => separated.push_bind(value),
                    Value::Real4(value) => separated.push_bind(value),
                    Value::Text(value) => separated.push_bind(value),
                    Value::Blob(value) => separated.push_bind(value),
                };
            }
        });
        builder.build().execute(&mut *$connection).await?;
    }};
}

/// Loads an export into the empty database at `url`, creating and migrating it first.
pub async fn import(
    url: &str,
    input: impl BufRead,
    mut progress: impl FnMut(&str),
) -> Result<Summary> {
    let mut lines = input.lines();
    let header = read_line(&mut lines)?;
    ensure!(
        header["format"] == FORMAT,
        "this file is not a SuperTag export"
    );
    ensure!(
        header["version"] == FORMAT_VERSION,
        "this export's format version {} is not one this release reads ({FORMAT_VERSION})",
        header["version"]
    );
    let version = header["schema_version"]
        .as_i64()
        .context("the export has no schema version")?;
    ensure!(
        version == SCHEMA_VERSION,
        "the export has schema version {version} and this release imports {SCHEMA_VERSION}: import it with SuperTag {}, the release that wrote it",
        header["release"].as_str().unwrap_or("unknown")
    );
    ensure!(
        is_empty(url).await?,
        "import needs an empty database, and this one already has tables"
    );
    // Creates the schema at this release's version, then lets go of the database.
    progress("Creating the schema");
    let store = crate::Store::open(url).await?;
    store.pool.close().await;
    drop(store);

    progress("Turning off triggers and foreign keys");
    let mut database = connect(url, false).await?;
    let tables = database.tables().await?;
    // Derived rows are part of the export, so triggers that would write them again stay off,
    // and foreign keys are checked once every row is in.
    let mut restore = Vec::new();
    match &mut database {
        Database::Sqlite(connection) => {
            sqlx::raw_sql("BEGIN IMMEDIATE")
                .execute(&mut *connection)
                .await?;
            let triggers: Vec<(String, String)> =
                sqlx::query_as("SELECT name, sql FROM sqlite_schema WHERE type = 'trigger'")
                    .fetch_all(&mut *connection)
                    .await?;
            for (name, sql) in triggers {
                sqlx::raw_sql(&format!("DROP TRIGGER {}", quote(&name)))
                    .execute(&mut *connection)
                    .await?;
                restore.push(sql);
            }
        }
        Database::Postgres(connection) => {
            sqlx::raw_sql("BEGIN").execute(&mut *connection).await?;
            let constraints: Vec<(String, String, String)> = sqlx::query_as(
                "SELECT CAST(c.conrelid::regclass AS TEXT), CAST(c.conname AS TEXT), pg_get_constraintdef(c.oid) FROM pg_constraint c JOIN pg_namespace n ON n.oid = c.connamespace WHERE c.contype = 'f' AND n.nspname = current_schema() ORDER BY 1, 2",
            )
            .fetch_all(&mut *connection)
            .await?;
            for (table, name, definition) in constraints {
                sqlx::raw_sql(&format!(
                    "ALTER TABLE {table} DROP CONSTRAINT {}",
                    quote(&name)
                ))
                .execute(&mut *connection)
                .await?;
                restore.push(format!(
                    "ALTER TABLE {table} ADD CONSTRAINT {} {definition}",
                    quote(&name)
                ));
            }
            for table in &tables {
                let name = quote(&table.name);
                sqlx::raw_sql(&format!("ALTER TABLE {name} DISABLE TRIGGER USER"))
                    .execute(&mut *connection)
                    .await?;
                restore.push(format!("ALTER TABLE {name} ENABLE TRIGGER USER"));
            }
        }
    }
    // Rows the migrations seeded give way to the export's.
    for table in &tables {
        database
            .execute(&format!("DELETE FROM {}", quote(&table.name)))
            .await?;
    }

    let mut seen = std::collections::BTreeSet::new();
    let mut total = 0u64;
    let mut current: Option<(&Table, Vec<&Column>)> = None;
    let mut batch: Vec<Vec<Value>> = Vec::new();
    let mut batch_bytes = 0;
    let end = loop {
        let item = read_line(&mut lines)?;
        if let Json::Array(cells) = item {
            let (table, columns) = current
                .as_ref()
                .context("the export has a row before its table")?;
            ensure!(
                cells.len() == columns.len(),
                "a row of {} has {} values for {} columns",
                table.name,
                cells.len(),
                columns.len()
            );
            let row = columns
                .iter()
                .zip(cells)
                .map(|(column, cell)| {
                    value(column.kind, cell)
                        .with_context(|| format!("{}.{}", table.name, column.name))
                })
                .collect::<Result<Vec<_>>>()?;
            batch_bytes += row.iter().map(size).sum::<usize>();
            batch.push(row);
            total += 1;
            if (batch.len() + 1) * columns.len() > MAX_PARAMETERS || batch_bytes > MAX_BATCH_BYTES {
                match &mut database {
                    Database::Sqlite(connection) => {
                        flush!(sqlx::Sqlite, connection, table, columns, batch);
                    }
                    Database::Postgres(connection) => {
                        flush!(sqlx::Postgres, connection, table, columns, batch);
                    }
                }
                batch_bytes = 0;
            }
            continue;
        }
        if let Some((table, columns)) = &current
            && !batch.is_empty()
        {
            match &mut database {
                Database::Sqlite(connection) => {
                    flush!(sqlx::Sqlite, connection, table, columns, batch);
                }
                Database::Postgres(connection) => {
                    flush!(sqlx::Postgres, connection, table, columns, batch);
                }
            }
            batch_bytes = 0;
        }
        if let Some(end) = item.get("end") {
            break end.clone();
        }
        let name = item["table"]
            .as_str()
            .context("the export has a line that is neither a table, a row, nor its end")?;
        let table = tables
            .iter()
            .find(|table| table.name == name)
            .with_context(|| format!("this release has no table {name}"))?;
        ensure!(seen.insert(name.to_owned()), "the export repeats {name}");
        progress(&format!("Loading {name}"));
        let file_columns = item["columns"]
            .as_array()
            .with_context(|| format!("{name} has no columns"))?;
        let mut columns = Vec::with_capacity(file_columns.len());
        for column in file_columns {
            let column_name = column[0].as_str().context("a column has no name")?;
            let target = table
                .columns
                .iter()
                .find(|target| target.name == column_name)
                .with_context(|| format!("this release has no column {name}.{column_name}"))?;
            ensure!(
                column[1] == target.kind.class(),
                "{name}.{column_name} is {} in the export and {} here",
                column[1],
                target.kind.class()
            );
            columns.push(target);
        }
        ensure!(
            columns.len() == table.columns.len(),
            "the export lacks columns of {name}"
        );
        current = Some((table, columns));
    };
    ensure!(
        end["rows"] == total && end["tables"] == seen.len(),
        "the export's last line counts {} rows in {} tables, but it holds {total} in {}",
        end["rows"],
        end["tables"],
        seen.len()
    );
    ensure!(
        seen.len() == tables.len(),
        "the export lacks tables this release has: {}",
        tables
            .iter()
            .filter(|table| !seen.contains(&table.name))
            .map(|table| table.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    ensure!(
        lines.next().is_none(),
        "the export continues past its last line"
    );

    progress("Restoring triggers and checking foreign keys");
    for sql in &restore {
        database.execute(sql).await?;
    }
    if let Database::Sqlite(connection) = &mut database {
        // The trace index was not copied, and its triggers were off while the rows went in.
        sqlx::raw_sql(&format!(
            "INSERT INTO {SQLITE_TRACE_SEARCH} ({SQLITE_TRACE_SEARCH}) VALUES ('rebuild')"
        ))
        .execute(&mut *connection)
        .await?;
        let broken: Vec<(String,)> =
            sqlx::query_as("SELECT \"table\" FROM pragma_foreign_key_check")
                .fetch_all(&mut *connection)
                .await?;
        if let Some((table,)) = broken.first() {
            bail!(
                "{} rows of the export refer to rows it lacks, first in {table}",
                broken.len()
            );
        }
    }
    database.execute("COMMIT").await?;
    Ok(Summary {
        schema_version: version,
        tables: tables.len(),
        rows: total,
    })
}
