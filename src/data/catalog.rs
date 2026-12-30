//! Server-owned PostGIS catalog and bounded, typed, parameterized filters.
//! No request can choose a connection string, arbitrary relation, or raw SQL.
use anyhow::{anyhow, ensure, Context, Result};
use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::Semaphore, time::timeout};
use tokio_postgres::{types::{ToSql,Type}, NoTls, Transaction};

const MAX_SOURCES: usize = 16;
const MAX_TABLES: usize = 64;
const MAX_COLUMNS: usize = 256;
const MAX_TREE_NODES: usize = 128;
const MAX_FILTER_NODES: usize = 64;
const MAX_DEPTH: usize = 8;
const MAX_VALUE_BYTES: usize = 512;
const MAX_PREVIEW_LIMIT: u32 = 1000;
const METADATA_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogConfig {
    #[serde(default)]
    pub sources: Vec<SourceConfig>,
    #[serde(default)]
    pub trees: Vec<SourceTree>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceConfig {
    pub id: String,
    pub title: String,
    // Never serialized. Read only on the server when a configured alias is used.
    pub dsn_env: String,
    pub tables: Vec<TableRef>,
}
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TableRef {
    pub id: String,
    pub schema: String,
    pub table: String,
    pub geometry_column: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceTree {
    pub source_id: String,
    pub table_id: String,
    pub nodes: Vec<TreeNode>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TreeNode {
    Group {
        id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<FilterExpr>,
        children: Vec<TreeNode>,
    },
    Layer {
        layer_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<FilterExpr>,
    },
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum FilterExpr {
    And { children: Vec<FilterExpr> },
    Or { children: Vec<FilterExpr> },
    Eq { column: String, value: Value },
    Ne { column: String, value: Value },
    Lt { column: String, value: Value },
    Lte { column: String, value: Value },
    Gt { column: String, value: Value },
    Gte { column: String, value: Value },
    IsNull { column: String },
    IsNotNull { column: String },
}
impl FilterExpr {
    fn comparison(&self) -> Option<(&str, &str, Option<&Value>)> {
        Some(match self {
            Self::Eq { column, value } => (column, "eq", Some(value)),
            Self::Ne { column, value } => (column, "ne", Some(value)),
            Self::Lt { column, value } => (column, "lt", Some(value)),
            Self::Lte { column, value } => (column, "lte", Some(value)),
            Self::Gt { column, value } => (column, "gt", Some(value)),
            Self::Gte { column, value } => (column, "gte", Some(value)),
            Self::IsNull { column } => (column, "is_null", None),
            Self::IsNotNull { column } => (column, "is_not_null", None),
            Self::And { .. } | Self::Or { .. } => return None,
        })
    }
    pub fn validate(&self) -> Result<()> {
        self.validate_node(1, &mut 0)
    }
    fn validate_node(&self, depth: usize, count: &mut usize) -> Result<()> {
        *count += 1;
        ensure!(
            depth <= MAX_DEPTH && *count <= MAX_FILTER_NODES,
            "filter exceeds nesting/node limit"
        );
        match self {
            Self::And { children } | Self::Or { children } => {
                ensure!(
                    !children.is_empty() && children.len() <= MAX_FILTER_NODES,
                    "invalid filter group size"
                );
                for child in children {
                    child.validate_node(depth + 1, count)?;
                }
            }
            _ => {
                let (column, _, value) = self.comparison().expect("comparison");
                identifier(column)?;
                if let Some(value) = value {
                    ensure!(
                        matches!(value, Value::Bool(_) | Value::Number(_) | Value::String(_)),
                        "filter value must be a non-null scalar; use is_null"
                    );
                    if let Some(s) = value.as_str() {
                        ensure!(
                            s.len() <= MAX_VALUE_BYTES && !s.contains('\0'),
                            "filter string invalid or too long"
                        );
                    }
                }
            }
        }
        Ok(())
    }
}
fn identifier(name: &str) -> Result<&str> {
    let mut chars = name.chars();
    ensure!(
        name.len() <= 63
            && matches!(chars.next(),Some(c) if c.is_ascii_alphabetic()||c=='_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "invalid PostgreSQL identifier"
    );
    Ok(name)
}
fn public_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 80
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "invalid catalog id"
    );
    Ok(())
}
fn title(value: &str) -> Result<()> {
    ensure!(
        !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(|c| c.is_control()),
        "invalid catalog title"
    );
    Ok(())
}
#[derive(Clone)]
pub struct LeafBinding {
    source_id: String,
    pub table: TableRef,
    pub filter: Option<FilterExpr>,
}
impl LeafBinding {
    pub fn source_id(&self) -> &str {
        &self.source_id
    }
}
pub struct Catalog {
    config: CatalogConfig,
    leaves: HashMap<String, LeafBinding>,
    permits: Semaphore,
}
impl Catalog {
    pub fn new(config: CatalogConfig) -> Result<Self> {
        ensure!(
            config.sources.len() <= MAX_SOURCES && config.trees.len() <= MAX_TABLES,
            "catalog exceeds source/tree limit"
        );
        let mut sources = HashMap::new();
        let mut table_count = 0;
        for source in &config.sources {
            public_id(&source.id)?;
            title(&source.title)?;
            identifier(&source.dsn_env)?;
            ensure!(
                sources.insert(source.id.as_str(), source).is_none(),
                "duplicate source id"
            );
            let mut ids = HashSet::new();
            for table in &source.tables {
                table_count += 1;
                ensure!(table_count <= MAX_TABLES, "too many configured tables");
                public_id(&table.id)?;
                identifier(&table.schema)?;
                identifier(&table.table)?;
                identifier(&table.geometry_column)?;
                ensure!(
                    ids.insert(table.id.as_str()),
                    "duplicate table id in source"
                );
                ensure!(
                    !matches!(table.schema.as_str(), "pg_catalog" | "information_schema")
                        && !table.schema.starts_with("pg_"),
                    "system schemas cannot be exposed"
                );
            }
        }
        let mut leaves = HashMap::new();
        let mut groups = HashSet::new();
        let mut count = 0;
        for tree in &config.trees {
            let source = sources
                .get(tree.source_id.as_str())
                .context("unknown tree source")?;
            let table = source
                .tables
                .iter()
                .find(|t| t.id == tree.table_id)
                .context("unknown tree table")?;
            collect_nodes(
                &tree.nodes,
                source,
                table,
                &[],
                1,
                &mut count,
                &mut groups,
                &mut leaves,
            )?;
        }
        Ok(Self {
            config,
            leaves,
            permits: Semaphore::new(4),
        })
    }
    pub fn leaf(&self, layer_id: &str) -> Option<&LeafBinding> {
        self.leaves.get(layer_id)
    }
    pub fn leaf_ids(&self) -> impl Iterator<Item = &str> {
        self.leaves.keys().map(String::as_str)
    }
    pub fn project_binding(
        &self,
        sid: &str,
        tid: &str,
        filter: Option<FilterExpr>,
    ) -> Result<LeafBinding> {
        let (_, table) = self
            .resolve(sid, tid)
            .context("unknown configured catalog alias")?;
        if let Some(f) = &filter {
            f.validate()?;
        }
        Ok(LeafBinding {
            source_id: sid.to_owned(),
            table: table.clone(),
            filter,
        })
    }
    pub fn leaf_dsn(&self, binding: &LeafBinding) -> Result<String> {
        let source = self
            .config
            .sources
            .iter()
            .find(|s| s.id == binding.source_id)
            .context("unknown source")?;
        self.dsn(source)
    }
    fn resolve(&self, sid: &str, tid: &str) -> Option<(&SourceConfig, &TableRef)> {
        let source = self.config.sources.iter().find(|s| s.id == sid)?;
        Some((source, source.tables.iter().find(|t| t.id == tid)?))
    }
    fn dsn(&self, source: &SourceConfig) -> Result<String> {
        // Never surface env-var name, connection string or PostgreSQL error.
        std::env::var(&source.dsn_env)
            .map_err(|_| anyhow!("configured PostGIS connection unavailable"))
    }
    pub fn public_manifest(&self) -> Value {
        json!({"sources":self.config.sources.iter().map(|s|json!({"id":s.id,"title":s.title,"tables":s.tables})).collect::<Vec<_>>(),"trees":self.config.trees})
    }
}
#[allow(clippy::too_many_arguments)]
fn collect_nodes(
    nodes: &[TreeNode],
    source: &SourceConfig,
    table: &TableRef,
    ancestors: &[FilterExpr],
    depth: usize,
    count: &mut usize,
    groups: &mut HashSet<String>,
    leaves: &mut HashMap<String, LeafBinding>,
) -> Result<()> {
    ensure!(
        depth <= MAX_DEPTH && !nodes.is_empty(),
        "empty or excessively nested layer tree"
    );
    for node in nodes {
        *count += 1;
        ensure!(*count <= MAX_TREE_NODES, "too many layer tree nodes");
        match node {
            TreeNode::Group {
                id,
                title: label,
                filter,
                children,
            } => {
                public_id(id)?;
                title(label)?;
                ensure!(groups.insert(id.clone()), "duplicate group id");
                let mut inherited = ancestors.to_vec();
                if let Some(f) = filter {
                    f.validate()?;
                    inherited.push(f.clone());
                }
                collect_nodes(
                    children,
                    source,
                    table,
                    &inherited,
                    depth + 1,
                    count,
                    groups,
                    leaves,
                )?;
            }
            TreeNode::Layer { layer_id, filter } => {
                public_id(layer_id)?;
                let mut inherited = ancestors.to_vec();
                if let Some(f) = filter {
                    f.validate()?;
                    inherited.push(f.clone());
                }
                let filter = match inherited.len() {
                    0 => None,
                    1 => inherited.pop(),
                    _ => Some(FilterExpr::And {
                        children: inherited,
                    }),
                };
                if let Some(f) = &filter {
                    f.validate()?;
                }
                ensure!(
                    leaves
                        .insert(
                            layer_id.clone(),
                            LeafBinding {
                                source_id: source.id.clone(),
                                table: table.clone(),
                                filter
                            }
                        )
                        .is_none(),
                    "duplicate layer tree leaf"
                );
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Integer,
    Number,
    Boolean,
    Text,
    Uuid,
    Geometry,
    Unsupported,
}
impl ColumnKind {
    fn from_pg(typ: &str, builtin: bool, is_geom: bool) -> Self {
        if is_geom {
            return Self::Geometry;
        }
        if !builtin {
            return Self::Unsupported;
        }
        match typ {
            "int2" | "int4" | "int8" => Self::Integer,
            "float4" | "float8" | "numeric" => Self::Number,
            "bool" => Self::Boolean,
            "text" | "varchar" | "bpchar" | "name" => Self::Text,
            "uuid" => Self::Uuid,
            _ => Self::Unsupported,
        }
    }
    fn operators(self) -> &'static [&'static str] {
        match self {
            Self::Integer | Self::Number => &[
                "eq",
                "ne",
                "lt",
                "lte",
                "gt",
                "gte",
                "is_null",
                "is_not_null",
            ],
            Self::Boolean | Self::Text | Self::Uuid => &["eq", "ne", "is_null", "is_not_null"],
            Self::Unsupported | Self::Geometry => &[],
        }
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct ColumnMetadata {
    pub name: String,
    pub pg_type: String,
    pub kind: ColumnKind,
    pub nullable: bool,
    pub operators: Vec<String>,
    #[serde(skip)]
    type_name: String,
}
impl ColumnMetadata {
    fn from_pg(
        name: String,
        pg_type: String,
        type_name: String,
        builtin: bool,
        nullable: bool,
        is_geom: bool,
    ) -> Self {
        let kind = if identifier(&name).is_ok() {
            ColumnKind::from_pg(&type_name, builtin, is_geom)
        } else {
            ColumnKind::Unsupported
        };
        Self {
            name,
            pg_type,
            kind,
            nullable,
            operators: kind.operators().iter().map(|v| (*v).to_owned()).collect(),
            type_name,
        }
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct TableMetadata {
    pub id: String,
    pub schema: String,
    pub table: String,
    pub geometry_column: String,
    pub geometry_type: String,
    pub srid: i32,
    pub columns: Vec<ColumnMetadata>,
}
/// Typed schema for an already verified saved SELECT's exposed output.
pub(crate) fn saved_query_output_metadata(g:&crate::data::saved_select::GeometryContract,v:&crate::data::saved_select::metadata::VerifiedSelect)->Result<TableMetadata>{
 ensure!(v.fields==g.fields&&v.column_types.len()==g.fields.len(),"saved SELECT output schema differs");
 let mut columns=Vec::new();
 for name in g.fields.keys(){
  let ty=v.column_types.get(name).context("saved SELECT scalar type missing")?;
  let column=ColumnMetadata::from_pg(name.clone(),ty.clone(),ty.clone(),true,true,false);
  ensure!(!matches!(column.kind,ColumnKind::Unsupported|ColumnKind::Geometry),"saved SELECT field type is unsupported");
  columns.push(column);
 }
 Ok(TableMetadata{id:"saved_query".into(),schema:"".into(),table:"".into(),geometry_column:g.column.clone(),geometry_type:g.geometry_type.clone(),srid:g.srid as i32,columns})
}
/// Distinguish a missing configured physical relation/column from an
/// existing relation denied by PostgreSQL. Only the former is recoverable.
/// Called only when the normal registered-geometry lookup returned no row;
/// healthy tile queries keep the same metadata round trips.
pub(crate) async fn unavailable_geometry(tx:&Transaction<'_>,schema:&str,table:&str,geom:&str)->anyhow::Error{
    use crate::source_failure::{driver_failure,DriverPhase,SourceFailure,SourceFailureKind};
    let row=tx.query_opt(r#"SELECT pg_catalog.has_table_privilege(c.oid,'SELECT'),EXISTS(SELECT 1 FROM pg_catalog.pg_attribute a WHERE a.attrelid=c.oid AND a.attname=$3 AND a.attnum>0 AND NOT a.attisdropped) FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=$1 AND c.relname=$2"#,&[&schema,&table,&geom]).await;
    match row{
        Err(e)=>driver_failure(e,DriverPhase::Metadata,"configured relation metadata unavailable"),
        Ok(None)=>SourceFailure(SourceFailureKind::MissingRelation).into(),
        Ok(Some(r))=>match (r.try_get::<_,bool>(0),r.try_get::<_,bool>(1)){
            (Ok(true),Ok(false))=>SourceFailure(SourceFailureKind::MissingRelation).into(),
            // No SELECT permission, unsupported/unregistered geometry, invalid
            // metadata or unknown security state remains fatal.
            _=>anyhow!("configured geometry column is inaccessible or not registered"),
        },
    }
}
// Fixed SQL, explicitly known built-in parameter types. query_typed sends
// Parse/Bind/Describe/Execute/Sync together instead of preparing in a separate
// protocol roundtrip. PostgreSQL still checks current schema and permissions.
const INSPECT_TABLE_SQL:&str=r#"SELECT g.srid,g.type,a.attname::text,
pg_catalog.format_type(a.atttypid,a.atttypmod),ty.typname::text,ns.nspname='pg_catalog',NOT a.attnotnull
FROM public.geometry_columns g
JOIN pg_catalog.pg_namespace s ON s.nspname=g.f_table_schema
JOIN pg_catalog.pg_class c ON c.relnamespace=s.oid AND c.relname=g.f_table_name
JOIN pg_catalog.pg_attribute a ON a.attrelid=c.oid
JOIN pg_catalog.pg_type ty ON ty.oid=a.atttypid JOIN pg_catalog.pg_namespace ns ON ns.oid=ty.typnamespace
WHERE g.f_table_schema=$1 AND g.f_table_name=$2 AND g.f_geometry_column=$3
AND c.relkind IN ('r','p','m') AND pg_catalog.has_table_privilege(c.oid,'SELECT')
AND a.attnum>0 AND NOT a.attisdropped ORDER BY a.attnum LIMIT $4"#;
/// Query only the explicitly configured relation and geometry. No row samples,
/// row counts, scans of arbitrary schemas, information returned by views, or writes.
pub async fn inspect_table(tx: &Transaction<'_>, table: &TableRef) -> Result<TableMetadata> {
    identifier(&table.schema)?;
    identifier(&table.table)?;
    identifier(&table.geometry_column)?;
    use crate::source_failure::{driver_failure,DriverPhase};
    // No metadata cache: DDL, grants and generation changes stay visible on
    // every request. Parameters are fixed TEXT/INT8, never interpolated SQL.
    let limit=(MAX_COLUMNS+1) as i64;
    let rows=tx.query_typed(INSPECT_TABLE_SQL,&[
        (&table.schema,Type::TEXT),(&table.table,Type::TEXT),
        (&table.geometry_column,Type::TEXT),(&limit,Type::INT8),
    ]).await.map_err(|e|driver_failure(e,DriverPhase::Metadata,"configured PostGIS metadata unavailable"))?;
    decode_table_metadata(tx,table,rows).await
}

pub(crate) const fn render_metadata_setup(grouped:bool)->&'static str{
    if grouped{"SET LOCAL statement_timeout = '2500ms'; SET LOCAL lock_timeout = '2s'; SET LOCAL search_path = pg_catalog, public;"}
    else{"SET LOCAL statement_timeout = '10s'; SET LOCAL lock_timeout = '2s'; SET LOCAL search_path = pg_catalog, public;"}
}
/// Pipeline only fixed transaction setup and the live catalog read *after*
/// BEGIN READ ONLY succeeds. The biased first poll queues SET LOCAL before
/// the typed metadata request on the same connection. PostgreSQL executes
/// them in wire order, and any setup failure aborts the transaction; neither
/// result is accepted until both succeed. No user SQL or mutable metadata
/// cache, no speculative spatial SELECT, no lease reuse on failure.
pub(crate) async fn inspect_render_table(tx:&Transaction<'_>,table:&TableRef,grouped:bool)->Result<TableMetadata>{
    use crate::source_failure::{driver_failure,DriverPhase};
    let (_,metadata)=tokio::try_join!(biased;
        async{tx.batch_execute(render_metadata_setup(grouped)).await
            .map_err(|e|driver_failure(e,DriverPhase::Metadata,"PostGIS transaction configuration failed"))},
        inspect_table(tx,table)
    )?;
    Ok(metadata)
}

async fn decode_table_metadata(tx:&Transaction<'_>,table:&TableRef,rows:Vec<tokio_postgres::Row>)->Result<TableMetadata>{
    let Some(first)=rows.first() else{
        return Err(unavailable_geometry(tx,&table.schema,&table.table,&table.geometry_column).await);
    };
    ensure!(rows.len()<=MAX_COLUMNS,"configured relation is inaccessible, unsupported, or exceeds column limit");
    let srid:i32=first.try_get(0).map_err(|_|anyhow!("invalid configured geometry SRID"))?;
    let geometry_type:String=first.try_get(1).map_err(|_|anyhow!("invalid configured geometry type"))?;
    ensure!(srid>0,"configured geometry must declare positive SRID");
    let mut columns = Vec::with_capacity(rows.len());
    for row in rows {
        let name: String = row
            .try_get(2)
            .map_err(|_| anyhow!("invalid column metadata"))?;
        columns.push(ColumnMetadata::from_pg(
            name.clone(),
            row.try_get(3)
                .map_err(|_| anyhow!("invalid column metadata"))?,
            row.try_get(4)
                .map_err(|_| anyhow!("invalid column metadata"))?,
            row.try_get(5)
                .map_err(|_| anyhow!("invalid column metadata"))?,
            row.try_get(6)
                .map_err(|_| anyhow!("invalid column metadata"))?,
            name == table.geometry_column,
        ));
    }
    ensure!(
        columns
            .iter()
            .any(|c| c.name == table.geometry_column && c.kind == ColumnKind::Geometry),
        "configured geometry column inaccessible"
    );
    Ok(TableMetadata {
        id: table.id.clone(),
        schema: table.schema.clone(),
        table: table.table.clone(),
        geometry_column: table.geometry_column.clone(),
        geometry_type,
        srid,
        columns,
    })
}

#[derive(Debug)]
pub enum BoundValue {
    Integer(i64),
    Number(f64),
    Numeric(String),
    Text(String),
    Bool(bool),
    Uuid(String),
}
impl BoundValue {
    pub fn as_sql(&self) -> &(dyn ToSql + Sync) {
        match self {
            Self::Integer(v) => v,
            Self::Number(v) => v,
            Self::Numeric(v) | Self::Text(v) | Self::Uuid(v) => v,
            Self::Bool(v) => v,
        }
    }
    fn type_label(&self) -> &'static str {
        match self {
            Self::Integer(_) => "bigint",
            Self::Number(_) => "float8",
            Self::Numeric(_) => "numeric",
            Self::Text(_) => "text",
            Self::Bool(_) => "boolean",
            Self::Uuid(_) => "uuid",
        }
    }
    fn placeholder(&self, index: usize) -> String {
        match self {
            Self::Numeric(_) => format!("${index}::text::numeric"),
            Self::Uuid(_) => format!("${index}::text::uuid"),
            _ => format!("${index}::{}", self.type_label()),
        }
    }
}
#[derive(Debug)]
pub struct CompiledFilter {
    pub predicate: String,
    pub parameters: Vec<BoundValue>,
}
fn bind(column: &ColumnMetadata, value: &Value) -> Result<BoundValue> {
    Ok(match column.kind {
        ColumnKind::Integer => {
            BoundValue::Integer(value.as_i64().context("integer value required")?)
        }
        ColumnKind::Number if column.type_name == "numeric" => {
            let v = value
                .as_number()
                .context("numeric value required")?
                .to_string();
            BoundValue::Numeric(v)
        }
        ColumnKind::Number => BoundValue::Number(
            value
                .as_f64()
                .filter(|v| v.is_finite())
                .context("finite number required")?,
        ),
        ColumnKind::Boolean => BoundValue::Bool(value.as_bool().context("boolean value required")?),
        ColumnKind::Text => {
            BoundValue::Text(value.as_str().context("string value required")?.to_owned())
        }
        ColumnKind::Uuid => {
            let v = value.as_str().context("UUID string required")?;
            ensure!(
                v.len() == 36
                    && v.bytes()
                        .enumerate()
                        .all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) {
                            b == b'-'
                        } else {
                            b.is_ascii_hexdigit()
                        }),
                "invalid UUID"
            );
            BoundValue::Uuid(v.to_owned())
        }
        _ => return Err(anyhow!("unsupported column type")),
    })
}
pub fn compile_filter(
    filter: &FilterExpr,
    metadata: &TableMetadata,
    first_parameter: usize,
) -> Result<CompiledFilter> {
    filter.validate()?;
    ensure!(
        (1..=1024).contains(&first_parameter),
        "invalid initial parameter index"
    );
    let mut parameters = Vec::new();
    fn compile_node(
        f: &FilterExpr,
        m: &TableMetadata,
        first: usize,
        params: &mut Vec<BoundValue>,
    ) -> Result<String> {
        match f {
            FilterExpr::And { children } | FilterExpr::Or { children } => {
                let parts = children
                    .iter()
                    .map(|c| compile_node(c, m, first, params))
                    .collect::<Result<Vec<_>>>()?;
                Ok(format!(
                    "({})",
                    parts.join(if matches!(f, FilterExpr::And { .. }) {
                        " AND "
                    } else {
                        " OR "
                    })
                ))
            }
            _ => {
                let (name, op, value) = f.comparison().expect("comparison");
                identifier(name)?;
                let column = m
                    .columns
                    .iter()
                    .find(|c| c.name == name)
                    .context("unknown or unexposed filter column")?;
                ensure!(
                    column.kind.operators().contains(&op),
                    "operator not supported for filter column type"
                );
                let left = format!("t.\"{name}\"");
                if value.is_none() {
                    return Ok(format!(
                        "({left} IS {}NULL)",
                        if op == "is_not_null" { "NOT " } else { "" }
                    ));
                }
                let value = bind(column, value.expect("comparison value"))?;
                let operator = match op {
                    "eq" => "=",
                    "ne" => "<>",
                    "lt" => "<",
                    "lte" => "<=",
                    "gt" => ">",
                    "gte" => ">=",
                    _ => unreachable!(),
                };
                let parameter = value.placeholder(first + params.len());
                params.push(value);
                Ok(format!("({left} {operator} {parameter})"))
            }
        }
    }
    let predicate = compile_node(filter, metadata, first_parameter, &mut parameters)?;
    Ok(CompiledFilter {
        predicate,
        parameters,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewRequest {
    #[serde(default)]
    filter: Option<FilterExpr>,
    /// Optional explicit projection for a generated template only. Column
    /// names are resolved against discovered scalar metadata; never raw SQL.
    #[serde(default)]
    columns: Option<Vec<String>>,
    #[serde(default = "default_preview_limit")]
    limit: u32,
}
fn default_preview_limit() -> u32 {
    100
}
fn preview_query(table: &TableMetadata, filter: Option<&FilterExpr>, limit: u32) -> Result<Value> {
    preview_query_with_columns(table, filter, limit, None)
}
fn validate_projection_names(columns: Option<&[String]>) -> Result<()> {
    if let Some(columns) = columns {
        ensure!(
            (1..=32).contains(&columns.len())
                && columns.iter().collect::<HashSet<_>>().len() == columns.len(),
            "select 1..=32 distinct columns"
        );
        for name in columns {
            identifier(name)?;
        }
    }
    Ok(())
}
fn preview_query_with_columns(
    table: &TableMetadata,
    filter: Option<&FilterExpr>,
    limit: u32,
    columns: Option<&[String]>,
) -> Result<Value> {
    ensure!(
        (1..=MAX_PREVIEW_LIMIT).contains(&limit),
        "preview limit must be 1..=1000"
    );
    identifier(&table.schema)?;
    identifier(&table.table)?;
    validate_projection_names(columns)?;
    let projection = if let Some(columns) = columns {
        for name in columns {
            ensure!(
                table.columns.iter().any(|c| c.name == *name
                    && !matches!(c.kind, ColumnKind::Geometry | ColumnKind::Unsupported)),
                "unknown or unsupported projection column"
            );
        }
        columns
            .iter()
            .map(|name| format!("t.\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        "t.*".to_owned()
    };
    let compiled = filter.map(|f| compile_filter(f, table, 1)).transpose()?;
    let mut params = compiled
        .as_ref()
        .map(|c| {
            c.parameters
                .iter()
                .enumerate()
                .map(|(i, v)| json!({"index":i+1,"type":v.type_label()}))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let limit_index = params.len() + 1;
    params.push(json!({"index":limit_index,"type":"bigint","role":"limit"}));
    let clause = compiled
        .map(|c| format!(" WHERE {}", c.predicate))
        .unwrap_or_default();
    Ok(
        json!({"sql":format!("SELECT {projection} FROM \"{}\".\"{}\" AS t{} LIMIT ${limit_index}::bigint",table.schema,table.table,clause),"parameters":params,"limit":limit,"executed":false}),
    )
}
struct CatalogError(StatusCode, String);
impl IntoResponse for CatalogError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
fn bad(e: anyhow::Error) -> CatalogError {
    CatalogError(StatusCode::BAD_REQUEST, e.to_string())
}
fn unavailable() -> CatalogError {
    CatalogError(
        StatusCode::SERVICE_UNAVAILABLE,
        "configured PostGIS metadata unavailable".into(),
    )
}
async fn discover(
    catalog: &Catalog,
    sid: &str,
    tid: &str,
) -> std::result::Result<TableMetadata, CatalogError> {
    let (source, table) = catalog.resolve(sid, tid).ok_or_else(|| {
        CatalogError(
            StatusCode::NOT_FOUND,
            "unknown configured source/table".into(),
        )
    })?;
    let _permit = catalog.permits.try_acquire().map_err(|_| unavailable())?;
    let dsn = catalog.dsn(source).map_err(|_| unavailable())?;
    let (mut client, connection) = timeout(METADATA_TIMEOUT, tokio_postgres::connect(&dsn, NoTls))
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    let task = tokio::spawn(async move {
        let _ = connection.await;
    });
    let metadata=timeout(METADATA_TIMEOUT,async {
        let tx=client.build_transaction().read_only(true).start().await.map_err(|_|unavailable())?;
        tx.batch_execute("SET LOCAL statement_timeout = '4s'; SET LOCAL lock_timeout = '1s'; SET LOCAL search_path = pg_catalog, public; SET LOCAL idle_in_transaction_session_timeout = '6s';").await.map_err(|_|unavailable())?;
        let metadata=inspect_table(&tx,table).await.map_err(|_|unavailable())?;
        tx.commit().await.map_err(|_|unavailable())?;
        Ok(metadata)
    }).await;
    drop(client);
    task.abort();
    metadata.map_err(|_| unavailable())?
}
/// SQL-WHERE text is parsed into typed predicates, never sent to PostGIS.
pub async fn project_manual_query(catalog:&Catalog,binding:&LeafBinding,sql:&str)->std::result::Result<Value,(StatusCode,String)>{
    let filter=crate::manual_query::parse(sql,&binding.table).map_err(|e|(StatusCode::BAD_REQUEST,e.to_string()))?;
    let table=discover(catalog,binding.source_id(),&binding.table.id).await.map_err(|e|(e.0,e.1))?;
    let effective=preview_bound_filter(binding,filter.clone(),100).map_err(|e|(StatusCode::BAD_REQUEST,e.to_string()))?;
    let template=preview_query(&table,effective.as_ref(),100).map_err(|e|(StatusCode::BAD_REQUEST,e.to_string()))?;
    Ok(json!({"filter":filter,"template":template,"executed":false,"geometry_column":table.geometry_column}))
}
/// Reuse the same bounded, read-only discovery for a project source editor.
pub async fn project_metadata(
    catalog: &Catalog,
    sid: &str,
    tid: &str,
) -> std::result::Result<Value, (StatusCode, String)> {
    let m = discover(catalog, sid, tid).await.map_err(|e| (e.0, e.1))?;
    serde_json::to_value(m).map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "metadata serialization failed".into(),
        )
    })
}
/// Build a read-only SQL template for an already activated leaf. The operator
/// binding (including inherited filters) cannot be replaced by the request.
/// Discovery uses the existing bounded read-only metadata transaction;
/// the generated SELECT and its parameters are never executed.
pub async fn project_query_preview(
    catalog: &Catalog,
    binding: &LeafBinding,
    req: PreviewRequest,
) -> std::result::Result<Value, (StatusCode, String)> {
    let bad_request = |e: anyhow::Error| (StatusCode::BAD_REQUEST, e.to_string());
    validate_projection_names(req.columns.as_deref()).map_err(bad_request)?;
    let filter = preview_bound_filter(binding, req.filter, req.limit).map_err(bad_request)?;
    let table = discover(catalog, binding.source_id(), &binding.table.id)
        .await
        .map_err(|e| (e.0, e.1))?;
    match req.columns.as_deref() {
        Some(columns) => {
            preview_query_with_columns(&table, filter.as_ref(), req.limit, Some(columns))
        }
        None => preview_query(&table, filter.as_ref(), req.limit),
    }
    .map_err(bad_request)
}
/// Read-only, bounded sampling tool for explicitly enabled AI agents.
/// Only administrator-allowlisted scalar columns of the selected catalog leaf;
/// no raw SQL, geometry, DDL, credentials, or unrestricted relation names.
pub async fn agent_sample(
    catalog: &Catalog,
    binding: &LeafBinding,
    columns: &[String],
    extra: Option<FilterExpr>,
    limit: u32,
    allowed: &[String],
) -> Result<Value> {
    ensure!(
        (1..=20).contains(&limit)
            && (1..=8).contains(&columns.len())
            && columns.iter().all(|c| allowed.contains(c))
            && columns.iter().collect::<HashSet<_>>().len() == columns.len(),
        "invalid or unapproved agent sample columns/limit"
    );
    fn permitted_filter(f: &FilterExpr, allowed: &[String]) -> bool {
        match f {
            FilterExpr::And { children } | FilterExpr::Or { children } => {
                children.iter().all(|c| permitted_filter(c, allowed))
            }
            _ => f
                .comparison()
                .is_some_and(|(c, _, _)| allowed.iter().any(|a| a == c)),
        }
    }
    ensure!(
        extra.as_ref().is_none_or(|f| permitted_filter(f, allowed)),
        "agent filter uses an unapproved column"
    );
    let filter = preview_bound_filter(binding, extra, limit)?;
    let _permit = catalog
        .permits
        .try_acquire()
        .context("PostGIS catalog busy")?;
    let dsn = catalog.leaf_dsn(binding)?;
    let (mut client, connection) =
        timeout(METADATA_TIMEOUT, tokio_postgres::connect(&dsn, NoTls)).await??;
    let task = tokio::spawn(async move {
        let _ = connection.await;
    });
    let result=timeout(METADATA_TIMEOUT,async {
        let tx=client.build_transaction().read_only(true).start().await?;
        tx.batch_execute("SET LOCAL statement_timeout = '4s'; SET LOCAL lock_timeout = '1s'; SET LOCAL search_path = pg_catalog, public; SET LOCAL idle_in_transaction_session_timeout = '6s';").await?;
        let table=inspect_table(&tx,&binding.table).await?;
        // Identifier validation is independent of model output; only discovered
        // builtin scalar columns may be cast. Limit each cell at the database.
        for c in columns {identifier(c)?;ensure!(table.columns.iter().any(|m| m.name==*c && !matches!(m.kind,ColumnKind::Geometry|ColumnKind::Unsupported)),"unsupported agent sample column");}
        let projection=columns.iter().map(|c|format!("left(t.\"{c}\"::text,256)")).collect::<Vec<_>>().join(", ");
        let comp=filter.as_ref().map(|f|compile_filter(f,&table,1)).transpose()?;
        let clause=comp.as_ref().map_or(String::new(),|c|format!(" WHERE {}",c.predicate));
        let mut params:Vec<&(dyn ToSql+Sync)>=comp.as_ref().map(|c|c.parameters.iter().map(BoundValue::as_sql).collect()).unwrap_or_default();
        let lim=i64::from(limit);params.push(&lim);
        let sql=format!("SELECT {projection} FROM \"{}\".\"{}\" AS t{clause} LIMIT ${}::bigint",table.schema,table.table,params.len());
        let rows=tx.query(&sql,&params).await?;
        let data=rows.iter().map(|r| (0..columns.len()).map(|i|r.get::<_,Option<String>>(i)).collect::<Vec<_>>()).collect::<Vec<_>>();
        tx.commit().await?;
        Ok::<_,anyhow::Error>(json!({"columns":columns,"rows":data,"limit":limit,"executed":true,"sample_only":true,"cells_truncated_to_chars":256}))
    }).await;
    drop(client);
    task.abort();
    result?
}
/// Only non-data fields from a planner node may leave the server. Discard
/// every Filter, Index Cond, Output, relation/index name and literal; none is
/// needed to diagnose the estimated scan shape. Unknown nodes remain generic.
fn safe_explain_node(line:&str)->Option<Value> {
    let (label,stats)=line.trim().split_once("(cost=")?;
    let child=label.starts_with("->");let label=label.trim().trim_start_matches("->").trim();
    if label.contains(':'){return None;}
    let stats=stats.strip_suffix(')')?;
    let (cost,rest)=stats.split_once(" rows=")?;
    let (start,total)=cost.split_once("..")?;
    let (rows,width)=rest.split_once(" width=")?;
    let start:f64=start.trim().parse().ok()?;let total:f64=total.trim().parse().ok()?;
    let rows:u64=rows.trim().parse().ok()?;let width:u64=width.trim().parse().ok()?;
    if !(start.is_finite()&&total.is_finite()&&start>=0.&&total>=start) {return None;}
    let kind=["Parallel Index Only Scan","Parallel Bitmap Heap Scan","Parallel Index Scan","Parallel Seq Scan","Bitmap Index Scan","Bitmap Heap Scan","Index Only Scan","Index Scan","Seq Scan","Gather Merge","Gather","Incremental Sort","Sort","HashAggregate","GroupAggregate","Aggregate","Limit","Merge Append","Append","Materialize","Memoize","Nested Loop","Hash Join","Merge Join","Hash","Result","Subquery Scan","Unique","Group","WindowAgg","BitmapAnd","BitmapOr","Tid Scan"]
        .into_iter().find(|k|label==*k||label.strip_prefix(*k).is_some_and(|tail|tail.starts_with(' '))).or_else(||child.then_some("Other"))?;
    Some(json!({"node":kind,"startup_cost":start,"total_cost":total,"estimated_rows":rows,"estimated_width":width}))
}
#[cfg(test)]
mod secure_explain_tests {
    use super::*;
    #[test]
    fn explain_nodes_are_estimates_and_never_reveal_raw_predicates_or_names(){
        let node=safe_explain_node("  -> Index Scan using SECRET_INDEX on private_table  (cost=0.42..8.44 rows=1 width=12)").unwrap();
        assert_eq!(node,json!({"node":"Index Scan","startup_cost":0.42,"total_cost":8.44,"estimated_rows":1,"estimated_width":12}));
        assert!(safe_explain_node("Filter: (sensitive = 'private')").is_none());
        assert!(safe_explain_node("Filter: x = '(cost=0..1 rows=5 width=1)'").is_none());
        assert!(safe_explain_node("Seq Scan on private  (cost=NaN..1 rows=2 width=1)").is_none());
    }
}
/// Plan-only analysis of a typed SELECT on one active leaf. No ANALYZE, no
/// model SQL strings, no raw planner response, no row retrieval. For this
/// tool the configured PostgreSQL role must also be a restricted reader on
/// the selected relation; a read-only transaction alone is not enough.
pub async fn agent_explain(catalog:&Catalog,binding:&LeafBinding,columns:&[String],extra:Option<FilterExpr>,limit:u32,allowed:&[String])->Result<Value> {
    ensure!((1..=20).contains(&limit)&&(1..=8).contains(&columns.len())&&columns.iter().all(|c|allowed.contains(c))&&columns.iter().collect::<HashSet<_>>().len()==columns.len(),"invalid or unapproved agent plan projection");
    fn permitted(f:&FilterExpr,allowed:&[String])->bool{match f{FilterExpr::And{children}|FilterExpr::Or{children}=>children.iter().all(|c|permitted(c,allowed)),_=>f.comparison().is_some_and(|(c,_,_)|allowed.iter().any(|a|a==c))}}
    ensure!(extra.as_ref().is_none_or(|f|permitted(f,allowed)),"agent plan filter uses an unapproved column");
    let filter=preview_bound_filter(binding,extra,limit)?;
    let _permit=catalog.permits.try_acquire().context("PostGIS catalog busy")?;
    let dsn=catalog.leaf_dsn(binding)?;
    let (mut client,connection)=timeout(METADATA_TIMEOUT,tokio_postgres::connect(&dsn,NoTls)).await??;
    let task=tokio::spawn(async move{let _=connection.await;});
    let result=timeout(METADATA_TIMEOUT,async {
        let tx=client.build_transaction().read_only(true).start().await?;
        tx.batch_execute("SET LOCAL statement_timeout = '4s'; SET LOCAL lock_timeout = '1s'; SET LOCAL search_path = pg_catalog, public; SET LOCAL idle_in_transaction_session_timeout = '6s';").await?;
        let table=inspect_table(&tx,&binding.table).await?;
        let role=tx.query_one(r#"SELECT NOT (r.rolsuper OR r.rolcreatedb OR r.rolcreaterole OR r.rolreplication OR r.rolbypassrls) AND NOT pg_catalog.has_table_privilege(c.oid,'INSERT,UPDATE,DELETE,TRUNCATE,TRIGGER') AND NOT pg_catalog.has_any_column_privilege(c.oid,'INSERT,UPDATE') AND current_setting('transaction_read_only')='on' FROM pg_catalog.pg_roles r, pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE r.rolname=current_user AND n.nspname=$1 AND c.relname=$2"#,&[&table.schema,&table.table]).await?;
        ensure!(role.try_get::<_,bool>(0)?,"agent EXPLAIN requires a restricted read-only relation role");
        for c in columns{identifier(c)?;ensure!(table.columns.iter().any(|m|m.name==*c&&!matches!(m.kind,ColumnKind::Geometry|ColumnKind::Unsupported)),"unsupported agent plan column");}
        let projection=columns.iter().map(|c|format!("t.\"{c}\"")).collect::<Vec<_>>().join(", ");
        let comp=filter.as_ref().map(|f|compile_filter(f,&table,1)).transpose()?;
        let clause=comp.as_ref().map_or(String::new(),|c|format!(" WHERE {}",c.predicate));
        let mut params:Vec<&(dyn ToSql+Sync)>=comp.as_ref().map(|c|c.parameters.iter().map(BoundValue::as_sql).collect()).unwrap_or_default();
        let lim=i64::from(limit);params.push(&lim);
        let sql=format!("EXPLAIN (ANALYZE FALSE, COSTS TRUE, VERBOSE FALSE, FORMAT TEXT) SELECT {projection} FROM \"{}\".\"{}\" AS t{clause} LIMIT ${}::bigint",table.schema,table.table,params.len());
        let plan=tx.query(&sql,&params).await?;
        let mut nodes=Vec::new();let mut bytes=0usize;
        for row in plan {let line:String=row.try_get(0)?;bytes=bytes.saturating_add(line.len());ensure!(bytes<=64*1024,"planner result exceeds byte budget");if let Some(node)=safe_explain_node(&line){ensure!(nodes.len()<64,"planner node budget exceeded");nodes.push(node);}}
        ensure!(!nodes.is_empty(),"no supported planner nodes");
        tx.commit().await?;
        Ok::<_,anyhow::Error>(json!({"planned":true,"analyzed":false,"query_executed":false,"rows_returned":false,"estimates_only":true,"restricted_role":true,"limit":limit,"nodes":nodes}))
    }).await;
    drop(client);task.abort();result?
}

/// Operator-facing paginated data view of an active catalog leaf. No raw
/// SQL, free-form relation, arbitrary columns or total row counts. Physical
/// row position is stable for an unchanged table, not a transactional cursor.
pub async fn inspect_page(catalog:&Catalog,binding:&LeafBinding,allowed:&[String],offset:u32,limit:u32)->Result<(Vec<geojson::Feature>,bool)> {
    ensure!(offset<=10_000 && (1..=50).contains(&limit) && allowed.len()<=16,"invalid attribute page");
    let _permit=catalog.permits.try_acquire().context("PostGIS catalog busy")?;
    let dsn=catalog.leaf_dsn(binding)?;
    let (mut client,connection)=timeout(METADATA_TIMEOUT,tokio_postgres::connect(&dsn,NoTls)).await.map_err(|_|anyhow!("attribute connection timed out"))?.map_err(|_|anyhow!("attribute connection failed"))?;
    let task=tokio::spawn(async move{let _=connection.await;});
    let result=timeout(METADATA_TIMEOUT,async {
        let tx=client.build_transaction().read_only(true).start().await.map_err(|_|anyhow!("attribute transaction failed"))?;
        tx.batch_execute("SET LOCAL statement_timeout = '4s'; SET LOCAL lock_timeout = '1s'; SET LOCAL search_path = pg_catalog, public; SET LOCAL idle_in_transaction_session_timeout = '6s';").await.map_err(|_|anyhow!("attribute transaction setup failed"))?;
        let table=inspect_table(&tx,&binding.table).await?;
        let mut projection=vec![];
        for c in allowed {identifier(c)?;if let Some(meta)=table.columns.iter().find(|m|m.name==*c && !matches!(m.kind,ColumnKind::Geometry|ColumnKind::Unsupported)){
            let _=meta;let val=format!(r#"to_jsonb(left(t."{c}"::text,256))"#);
            projection.push(format!("'{c}',{val}"));
        }}
        let props=format!("jsonb_build_object({})",projection.join(","));
        let compiled=binding.filter.as_ref().map(|f|compile_filter(f,&table,1)).transpose()?;
        let predicate=compiled.as_ref().map_or(String::new(),|c|format!(" AND ({})",c.predicate));
        let mut params:Vec<&(dyn ToSql+Sync)>=compiled.as_ref().map(|c|c.parameters.iter().map(BoundValue::as_sql).collect()).unwrap_or_default();
        let count=i64::from(limit)+1;let skip=i64::from(offset);params.push(&count);let count_at=params.len();params.push(&skip);let skip_at=params.len();
        let g=&table.geometry_column;
        // Geometry is optional and bounded, independent of attribute values.
        let sql=format!(r#"SELECT jsonb_build_object('type','Feature','properties',{props},'geometry',CASE WHEN ST_NPoints(t."{g}")<=1024 THEN ST_AsGeoJSON(ST_Transform(t."{g}",4326),9,0)::jsonb ELSE NULL END)::text FROM "{}"."{}" AS t WHERE t."{g}" IS NOT NULL AND NOT ST_IsEmpty(t."{g}"){predicate} ORDER BY t.tableoid,t.ctid LIMIT ${count_at}::bigint OFFSET ${skip_at}::bigint"#,table.schema,table.table);
        let rows=tx.query(&sql,&params).await.map_err(|_|anyhow!("attribute page query failed or timed out"))?;
        let mut page=Vec::new();let mut bytes=0usize;for row in rows{let raw:String=row.try_get(0).map_err(|_|anyhow!("invalid attribute row"))?;bytes+=raw.len();ensure!(bytes<=2*1024*1024,"attribute page exceeds byte budget; reduce page size");page.push(serde_json::from_str::<geojson::Feature>(&raw).map_err(|_|anyhow!("invalid geometry in attribute row"))?);}
        let more=page.len()>limit as usize;page.truncate(limit as usize);tx.commit().await.map_err(|_|anyhow!("attribute transaction completion failed"))?;Ok::<_,anyhow::Error>((page,more))
    }).await;
    drop(client);task.abort();result.map_err(|_|anyhow!("attribute page timed out"))?
}
fn preview_bound_filter(
    binding: &LeafBinding,
    extra: Option<FilterExpr>,
    limit: u32,
) -> Result<Option<FilterExpr>> {
    ensure!(
        (1..=MAX_PREVIEW_LIMIT).contains(&limit),
        "preview limit must be 1..=1000"
    );
    let filter = match (binding.filter.clone(), extra) {
        (Some(existing), Some(proposed)) => Some(FilterExpr::And {
            children: vec![existing, proposed],
        }),
        (existing, proposed) => existing.or(proposed),
    };
    if let Some(f) = &filter {
        f.validate()?;
    }
    Ok(filter)
}
// An explicit per-alias probe: no caller DSN, host, port, table name or SQL.
// One unavailable database does not take down the manifest, renderer, or
// other aliases. Only allowlisted table metadata is inspected in read-only
// transactions, and PostgreSQL errors/connection details never leave here.
async fn connection_status(
    State(catalog):State<Arc<Catalog>>,
    Path(sid):Path<String>,
)->std::result::Result<Json<Value>,CatalogError>{
    if std::env::var("MAP_PUBLIC_VIEWER").as_deref()==Ok("1"){
        return Err(CatalogError(StatusCode::FORBIDDEN,"connection probes unavailable in public viewer".into()));
    }
    let source=catalog.config.sources.iter().find(|s|s.id==sid)
        .ok_or_else(||CatalogError(StatusCode::NOT_FOUND,"unknown configured connection".into()))?;
    let not_checked=||source.tables.iter().map(|t|json!({"id":t.id,"status":"not_checked"})).collect::<Vec<_>>();
    let result=|status:&str,tables:Vec<Value>|Json(json!({
        "id":source.id,"status":status,"query_mode":"read_only","tables":tables
    }));
    let Ok(dsn)=catalog.dsn(source) else {return Ok(result("not_configured",not_checked()));};
    let Ok(_permit)=catalog.permits.try_acquire() else {return Ok(result("busy",not_checked()));};
    let started=tokio::time::Instant::now();
    let deadline=started+METADATA_TIMEOUT;
    let Ok(Ok((mut client,connection)))=tokio::time::timeout_at(deadline,tokio_postgres::connect(&dsn,NoTls)).await
        else{return Ok(result("unavailable",not_checked()));};
    let task=tokio::spawn(async move{let _=connection.await;});
    let mut tables=Vec::with_capacity(source.tables.len());
    for table in &source.tables{
        if tokio::time::Instant::now()>=deadline{
            tables.push(json!({"id":table.id,"status":"not_checked"}));
            continue;
        }
        let one=tokio::time::timeout_at(deadline,async{
            let tx=client.build_transaction().read_only(true).start().await.map_err(|_|anyhow!("metadata unavailable"))?;
            tx.batch_execute("SET LOCAL statement_timeout = '2s'; SET LOCAL lock_timeout = '500ms'; SET LOCAL search_path = pg_catalog, public; SET LOCAL idle_in_transaction_session_timeout = '3s';").await.map_err(|_|anyhow!("metadata unavailable"))?;
            let meta=inspect_table(&tx,table).await;
            // Keep each table isolated in its own transaction so an invalid
            // relation does not poison subsequent valid table probes.
            tx.rollback().await.map_err(|_|anyhow!("metadata unavailable"))?;
            meta
        }).await;
        tables.push(match one{
            Ok(Ok(meta))=>json!({"id":table.id,"status":"ready","srid":meta.srid,"geometry_type":meta.geometry_type}),
            Ok(Err(_))=>json!({"id":table.id,"status":"metadata_unavailable"}),
            Err(_)=>json!({"id":table.id,"status":"not_checked"}),
        });
    }
    drop(client);task.abort();
    let status=if tables.iter().all(|t|t["status"]=="ready"){"ready"}else{"partial"};
    let mut response=result(status,tables);
    response.0["elapsed_ms"]=json!(started.elapsed().as_millis().min(u128::from(u64::MAX))as u64);
    Ok(response)
}
async fn manifest(State(catalog): State<Arc<Catalog>>) -> Json<Value> {
    Json(catalog.public_manifest())
}
async fn metadata(
    State(catalog): State<Arc<Catalog>>,
    Path((sid, tid)): Path<(String, String)>,
) -> std::result::Result<Json<TableMetadata>, CatalogError> {
    Ok(Json(discover(&catalog, &sid, &tid).await?))
}
async fn preview(
    State(catalog): State<Arc<Catalog>>,
    Path((sid, tid)): Path<(String, String)>,
    Json(req): Json<PreviewRequest>,
) -> std::result::Result<Json<Value>, CatalogError> {
    if !(1..=MAX_PREVIEW_LIMIT).contains(&req.limit) {
        return Err(bad(anyhow!("preview limit must be 1..=1000")));
    }
    if let Some(filter) = &req.filter {
        filter.validate().map_err(bad)?;
    }
    validate_projection_names(req.columns.as_deref()).map_err(bad)?;
    let table = discover(&catalog, &sid, &tid).await?;
    let template = match req.columns.as_deref() {
        Some(columns) => {
            preview_query_with_columns(&table, req.filter.as_ref(), req.limit, Some(columns))
        }
        None => preview_query(&table, req.filter.as_ref(), req.limit),
    }
    .map_err(bad)?;
    Ok(Json(template))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldSampleRequest {
    column: String,
}
/// Explicit trusted-operator preview of one registered scalar field. Reuse
/// the established read-only bounded sample path rather than DISTINCT scans.
async fn field_sample(
    State(catalog): State<Arc<Catalog>>,
    Path((sid, tid)): Path<(String, String)>,
    Json(req): Json<FieldSampleRequest>,
) -> std::result::Result<Json<Value>, CatalogError> {
    // POST is deliberately unavailable in public viewer mode, including if
    // this router is mounted independently of the outer request guard.
    if std::env::var("MAP_PUBLIC_VIEWER").as_deref()==Ok("1") {
        return Err(CatalogError(StatusCode::FORBIDDEN,"field samples require the local operator".into()));
    }
    identifier(&req.column).map_err(bad)?;
    let binding=catalog.project_binding(&sid,&tid,None)
        .map_err(|_|CatalogError(StatusCode::NOT_FOUND,"unknown configured source/table".into()))?;
    let fields=vec![req.column];
    let sampled=agent_sample(&catalog,&binding,&fields,None,20,&fields).await
        .map_err(|err| if err.to_string()=="unsupported agent sample column" {
            CatalogError(StatusCode::BAD_REQUEST,"field is unavailable or not a supported scalar".into())
        } else {unavailable()})?;
    Ok(Json(sampled))
}
pub fn router(catalog: Arc<Catalog>) -> Router {
    Router::new()
        .route("/api/catalog", get(manifest))
        .route("/api/catalog/connections/{source_id}/status",get(connection_status))
        .route("/api/catalog/{source_id}/{table_id}", get(metadata))
        .route(
            "/api/catalog/{source_id}/{table_id}/query-preview",
            post(preview),
        )
        .route("/api/catalog/{source_id}/{table_id}/field-sample", post(field_sample))
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;

    fn sample_meta() -> TableMetadata {
        let col = |name: &str, t: &str| {
            ColumnMetadata::from_pg(name.into(), t.into(), t.into(), true, true, name == "geom")
        };
        TableMetadata {
            id: "places".into(),
            schema: "map_tile_test".into(),
            table: "places".into(),
            geometry_column: "geom".into(),
            geometry_type: "POINT".into(),
            srid: 3857,
            columns: vec![
                col("id", "text"),
                col("rank", "int4"),
                col("rating", "numeric"),
                col("open", "bool"),
                col("uid", "uuid"),
                col("geom", "geometry"),
                col("stamp", "timestamp"),
                col("strange-name", "text"),
            ],
        }
    }
    fn expr(data: Value) -> FilterExpr {
        serde_json::from_value(data).unwrap()
    }
    fn config() -> CatalogConfig {
        serde_json::from_value(json!({"sources":[{"id":"city","title":"City","dsn_env":"MAP_PRIVATE_DSN","tables":[{"id":"places","schema":"map_tile_test","table":"places","geometry_column":"geom"}]}],"trees":[{"source_id":"city","table_id":"places","nodes":[{"kind":"group","id":"g","title":"Rank","filter":{"op":"gte","column":"rank","value":1},"children":[{"kind":"group","id":"inner","title":"Open","filter":{"op":"eq","column":"open","value":true},"children":[{"kind":"layer","layer_id":"leaf","filter":{"op":"eq","column":"id","value":"A"}}]}]}]}]})).unwrap()
    }

    #[test]
    fn visual_preview_projection_is_typed_and_never_executed() {
        let table = sample_meta();
        let injection = "'; DROP TABLE places; --";
        let conditions = expr(
            json!({"op":"and","children":[{"op":"eq","column":"id","value":injection},{"op":"or","children":[{"op":"gt","column":"rank","value":5},{"op":"is_null","column":"uid"}]}]}),
        );
        let result = preview_query_with_columns(
            &table,
            Some(&conditions),
            20,
            Some(&["id".into(), "rank".into()]),
        )
        .unwrap();
        assert_eq!(result["executed"], false);
        assert!(result["sql"]
            .as_str()
            .unwrap()
            .starts_with("SELECT t.\"id\", t.\"rank\" FROM "));
        assert!(result["sql"].as_str().unwrap().contains(" OR "));
        assert!(!result.to_string().contains(injection));
        assert!(preview_query(&table, None, 1).unwrap()["sql"]
            .as_str()
            .unwrap()
            .starts_with("SELECT t.* FROM "));
        for invalid in [
            vec![],
            vec!["id".into(), "id".into()],
            vec!["geom".into()],
            vec!["stamp".into()],
            vec!["missing".into()],
            vec!["id;DROP TABLE x".into()],
            vec!["strange-name".into()],
            vec!["id".into(); 33],
        ] {
            assert!(
                preview_query_with_columns(&table, None, 1, Some(&invalid)).is_err(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn catalog_hierarchy_inherits_filters_and_hides_dsn_alias() {
        let catalog = Catalog::new(config()).unwrap();
        let leaf = catalog.leaf("leaf").unwrap();
        assert_eq!(leaf.table.schema, "map_tile_test");
        let filter = compile_filter(leaf.filter.as_ref().unwrap(), &sample_meta(), 9).unwrap();
        assert_eq!(filter.predicate,"((t.\"rank\" >= $9::bigint) AND (t.\"open\" = $10::boolean) AND (t.\"id\" = $11::text))");
        assert!(matches!(filter.parameters[0], BoundValue::Integer(1)));
        assert!(matches!(filter.parameters[1], BoundValue::Bool(true)));
        let manifest = catalog.public_manifest().to_string();
        assert!(!manifest.contains("MAP_PRIVATE_DSN") && !manifest.contains("dsn_env"));
        assert_eq!(catalog.leaf_ids().collect::<Vec<_>>(), vec!["leaf"]);
        assert!(Catalog::new(CatalogConfig::default())
            .unwrap()
            .public_manifest()["sources"]
            .as_array()
            .unwrap()
            .is_empty());
    }
    #[test]
    fn catalog_rejects_duplicate_and_unknown_refs() {
        let mut bad = config();
        bad.sources.push(bad.sources[0].clone());
        assert!(Catalog::new(bad).is_err());
        let mut bad = config();
        bad.trees[0].table_id = "some-other-table".into();
        assert!(Catalog::new(bad).is_err());
        let mut bad = config();
        bad.trees.push(bad.trees[0].clone());
        assert!(Catalog::new(bad).is_err());
        let mut bad = config();
        bad.sources[0].tables[0].schema = "pg_catalog".into();
        assert!(Catalog::new(bad).is_err());
        let mut bad = config();
        bad.sources[0].tables[0].table = "places;DROP TABLE x".into();
        assert!(Catalog::new(bad).is_err());
    }
    #[test]
    fn scoped_preview_preserves_binding_and_never_interpolates_values() {
        let catalog = Catalog::new(config()).unwrap();
        let leaf = catalog.leaf("leaf").unwrap();
        let base = preview_bound_filter(leaf, None, 100).unwrap();
        let injection = "' OR TRUE; DROP TABLE places; --";
        let extra = FilterExpr::Eq {
            column: "id".into(),
            value: json!(injection),
        };
        let combined = preview_bound_filter(leaf, Some(extra), 7).unwrap();
        let base = preview_query(&sample_meta(), base.as_ref(), 100).unwrap();
        let preview = preview_query(&sample_meta(), combined.as_ref(), 7).unwrap();
        assert_eq!(preview["executed"], false);
        assert_eq!(preview["limit"], 7);
        assert_eq!(
            preview["parameters"].as_array().unwrap().len(),
            base["parameters"].as_array().unwrap().len() + 1
        );
        assert!(preview["sql"].as_str().unwrap().contains(" AND "));
        assert!(!preview.to_string().contains(injection));
        assert!(preview_bound_filter(leaf, None, 0).is_err());
        assert!(preview_bound_filter(leaf, None, 1001).is_err());
        assert!(preview_bound_filter(
            leaf,
            Some(FilterExpr::IsNull {
                column: "x;bad".into()
            }),
            7
        )
        .is_err());
    }
    #[test]
    fn filter_validates_types_and_never_interpolates_values() {
        let meta = sample_meta();
        let injection = "' OR TRUE; DROP TABLE places; --";
        let e = expr(
            json!({"op":"or","children":[{"op":"eq","column":"id","value":injection},{"op":"and","children":[{"op":"lt","column":"rank","value":3},{"op":"gte","column":"rating","value":2.25},{"op":"is_not_null","column":"uid"}]}]}),
        );
        let compiled = compile_filter(&e, &meta, 9).unwrap();
        assert_eq!(compiled.predicate,"((t.\"id\" = $9::text) OR ((t.\"rank\" < $10::bigint) AND (t.\"rating\" >= $11::text::numeric) AND (t.\"uid\" IS NOT NULL)))");
        assert!(!compiled.predicate.contains(injection));
        assert!(matches!(&compiled.parameters[0],BoundValue::Text(v) if v==injection));
        assert!(matches!(&compiled.parameters[1], BoundValue::Integer(3)));
        assert!(matches!(&compiled.parameters[2],BoundValue::Numeric(v) if v=="2.25"));
        let preview = preview_query(&meta, Some(&e), 100).unwrap();
        assert_eq!(preview["executed"], false);
        assert!(!preview.to_string().contains(injection));
        assert!(preview["sql"]
            .as_str()
            .unwrap()
            .ends_with("LIMIT $4::bigint"));
        assert_eq!(preview["parameters"][3]["role"], "limit");
        for invalid in [
            json!({"op":"eq","column":"id;DROP TABLE places","value":"x"}),
            json!({"op":"eq","column":"missing","value":"x"}),
            json!({"op":"eq","column":"id","value":42}),
            json!({"op":"eq","column":"rank","value":1.5}),
            json!({"op":"eq","column":"open","value":"true"}),
            json!({"op":"eq","column":"uid","value":"not-uuid"}),
            json!({"op":"lt","column":"id","value":"abc"}),
            json!({"op":"is_null","column":"geom"}),
            json!({"op":"eq","column":"stamp","value":"2024-01-01"}),
            json!({"op":"eq","column":"strange-name","value":"x"}),
            json!({"op":"eq","column":"id","value":null}),
            json!({"op":"and","children":[]}),
        ] {
            assert!(compile_filter(&expr(invalid), &meta, 1).is_err());
        }
        assert!(
            serde_json::from_value::<FilterExpr>(json!({"op":"raw","sql":"SELECT *"})).is_err()
        );
        assert!(serde_json::from_value::<FilterExpr>(
            json!({"op":"eq","column":"rank","value":1,"sql":"x"})
        )
        .is_err());
        assert!(preview_query(&meta, None, 1001).is_err());
        assert!(preview_query(&meta, None, 0).is_err());
    }
    #[test]
    fn filter_bounds_and_metadata_type_allowlist() {
        let meta = sample_meta();
        let one = json!({"op":"eq","column":"id","value":"a"});
        assert!(compile_filter(
            &expr(json!({"op":"and","children":vec![one.clone();64]})),
            &meta,
            1
        )
        .is_err());
        let nested = (0..8).fold(one, |value, _| json!({"op":"and","children":[value]}));
        assert!(compile_filter(&expr(nested), &meta, 1).is_err());
        assert!(compile_filter(
            &expr(json!({"op":"eq","column":"id","value":"x".repeat(513)})),
            &meta,
            1
        )
        .is_err());
        assert_eq!(
            ColumnKind::from_pg("text", false, false),
            ColumnKind::Unsupported
        );
        assert!(meta
            .columns
            .iter()
            .find(|c| c.name == "stamp")
            .unwrap()
            .operators
            .is_empty());
    }
    #[tokio::test]
    async fn http_contract_and_request_allowlist_without_database() {
        let app = router(Arc::new(Catalog::new(config()).unwrap()));
        let call = |method: &str, uri: &str, body: &str| {
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_owned()))
                .unwrap()
        };
        let res = app
            .clone()
            .oneshot(call("GET", "/api/catalog", ""))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let actual = to_bytes(res.into_body(), 32 * 1024).await.unwrap();
        assert!(!String::from_utf8_lossy(&actual).contains("MAP_PRIVATE_DSN"));
        assert_eq!(
            app.clone()
                .oneshot(call("GET", "/api/catalog/evil/places", ""))
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            app.clone()
                .oneshot(call(
                    "POST",
                    "/api/catalog/city/places/query-preview",
                    r#"{"sql":"SELECT 1","dsn":"host=evil"}"#
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            app.clone()
                .oneshot(call(
                    "POST",
                    "/api/catalog/city/places/query-preview",
                    r#"{"filter":{"op":"eq","column":"x;DROP","value":1}}"#
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            app.clone()
                .oneshot(call(
                    "POST",
                    "/api/catalog/city/places/query-preview",
                    r#"{"limit":99999}"#
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            app.clone()
                .oneshot(call(
                    "POST",
                    "/api/catalog/city/places/query-preview",
                    &format!("{{\"filter\":\"{}\"}}", "x".repeat(33000))
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }
    #[tokio::test]
    async fn metadata_and_preview_real_readonly_fixture_if_configured_roundtrips() {
        // Same live read-only role/real PostGIS tables as the existing CI
        // fixture. Compare the exact previous sequential protocol with the
        // typed pipelined one, alternating order to limit warm-cache bias.
        let Ok(dsn)=std::env::var("MAP_TILE_TEST_POSTGIS_DSN") else{eprintln!("skipping configured metadata roundtrip fixture");return;};
        let (mut client,connection)=tokio_postgres::connect(&dsn,NoTls).await.unwrap();
        let driver=tokio::spawn(async move{let _=connection.await;});
        async fn old(tx:&Transaction<'_>,table:&TableRef,grouped:bool)->Result<TableMetadata>{
            tx.batch_execute(render_metadata_setup(grouped)).await?;
            let limit=(MAX_COLUMNS+1) as i64;
            let rows=tx.query(INSPECT_TABLE_SQL,&[&table.schema,&table.table,&table.geometry_column,&limit]).await?;
            decode_table_metadata(tx,table,rows).await
        }
        let mut baseline=Vec::new();let mut pipelined=Vec::new();
        for (i,name) in ["places","overview_polygons","parsed_features","wkb_mixed"].into_iter().enumerate(){
            let table=TableRef{id:name.into(),schema:"map_tile_test".into(),table:name.into(),geometry_column:"geom".into()};
            for round in 0..8{
                let grouped=(i+round)%2==1;
                let mut results=Vec::new();
                for fast in if (i+round)%2==0{[false,true]}else{[true,false]}{
                    let tx=client.build_transaction().read_only(true).start().await.unwrap();
                    let now=std::time::Instant::now();
                    let metadata=if fast{inspect_render_table(&tx,&table,grouped).await.unwrap()}else{old(&tx,&table,grouped).await.unwrap()};
                    let elapsed=now.elapsed().as_secs_f64()*1000.;
                    if fast{pipelined.push(elapsed);}else{baseline.push(elapsed);}
                    // Settings are checked outside the timed interval. The
                    // pipeline may not move SQL outside the read-only tx or
                    // accept a result before the configured setup succeeds.
                    let settings=tx.query_one("SELECT current_setting('transaction_read_only'),current_setting('statement_timeout'),current_setting('lock_timeout'),current_setting('search_path')",&[]).await.unwrap();
                    assert_eq!(settings.get::<_,String>(0),"on");
                    assert_eq!(settings.get::<_,String>(1),if grouped{"2500ms"}else{"10s"});
                    assert_eq!(settings.get::<_,String>(2),"2s");
                    assert_eq!(settings.get::<_,String>(3),"pg_catalog, public");
                    results.push(metadata);
                    tx.commit().await.unwrap();
                }
                assert_eq!(serde_json::to_value(&results[0]).unwrap(),serde_json::to_value(&results[1]).unwrap());
                assert!(results[0].columns.iter().zip(&results[1].columns).all(|(a,b)|a.type_name==b.type_name));
                if name=="places"{
                    let filter=expr(json!({"op":"eq","column":"id","value":"A"}));
                    let a=compile_filter(&filter,&results[0],9).unwrap();let b=compile_filter(&filter,&results[1],9).unwrap();
                    assert_eq!(a.predicate,b.predicate);
                    assert_eq!(a.parameters.iter().map(|p|p.type_label()).collect::<Vec<_>>(),b.parameters.iter().map(|p|p.type_label()).collect::<Vec<_>>());
                }
            }
        }
        // Live missing relation/geometry remains the same typed failure, not
        // a stale cached answer. Unknown/inaccessible metadata stays fatal.
        for (name,geom) in [("metadata_fixture_absent","geom"),("places","metadata_fixture_absent")] {
            let table=TableRef{id:"missing".into(),schema:"map_tile_test".into(),table:name.into(),geometry_column:geom.into()};
            let tx=client.build_transaction().read_only(true).start().await.unwrap();
            let err=inspect_render_table(&tx,&table,false).await.unwrap_err();
            assert_eq!(err.downcast_ref::<crate::source_failure::SourceFailure>().unwrap().0,crate::source_failure::SourceFailureKind::MissingRelation);
            tx.rollback().await.unwrap();
        }
        driver.abort();
        baseline.sort_by(f64::total_cmp);pipelined.sort_by(f64::total_cmp);
        let p=|v:&[f64],q:f64|v[((v.len()-1) as f64*q).round() as usize];
        eprintln!("POSTGIS METADATA NATIVE: {} paired setup+metadata reads; sequential median {:.3}ms p90 {:.3}ms; typed pipeline median {:.3}ms p90 {:.3}ms; exact metadata, filter types, settings and missing-source parity",baseline.len(),p(&baseline,0.5),p(&baseline,0.9),p(&pipelined,0.5),p(&pipelined,0.9));
        // No wall-clock speed assertion: CI/network scheduling is noisy.
        // The deterministic protocol contract and exact semantics are tested.
    }

    #[tokio::test]
    async fn metadata_and_preview_real_readonly_fixture_if_configured() {
        // CI fixture configured by other extension; never creates/modifies data.
        if std::env::var("MAP_TILE_TEST_POSTGIS_DSN").is_err() {
            eprintln!("skipping configured live metadata fixture");
            return;
        }
        let cfg:CatalogConfig=serde_json::from_value(json!({"sources":[{"id":"city","title":"Fixture","dsn_env":"MAP_TILE_TEST_POSTGIS_DSN","tables":[{"id":"places","schema":"map_tile_test","table":"places","geometry_column":"geom"}]}]})).unwrap();
        let c = Catalog::new(cfg).unwrap();
        let metadata = discover(&c, "city", "places")
            .await
            .map_err(|e| e.1)
            .unwrap();
        assert_eq!(metadata.srid, 3857);
        assert_eq!(metadata.geometry_type.to_ascii_uppercase(), "POINT");
        assert!(metadata
            .columns
            .iter()
            .any(|c| c.name == "id" && c.kind == ColumnKind::Text));
        let filter = expr(json!({"op":"eq","column":"id","value":"A"}));
        let query = preview_query(&metadata, Some(&filter), 10).unwrap();
        assert_eq!(query["executed"], false);
        assert!(query["sql"].as_str().unwrap().contains("$1::text"));
        let binding = LeafBinding {
            source_id: "city".into(),
            table: c.resolve("city", "places").unwrap().1.clone(),
            filter: Some(filter),
        };
        let approved = vec!["id".to_owned()];
        let result = agent_sample(&c, &binding, &approved, None, 10, &approved)
            .await
            .unwrap();
        assert_eq!(result["rows"], json!([["A"]]));
        assert!(
            agent_sample(&c, &binding, &["geom".into()], None, 10, &approved)
                .await
                .is_err()
        );
    }
}
