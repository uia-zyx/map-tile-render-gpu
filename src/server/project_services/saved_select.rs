//! Read-only user-authored spatial SELECT lowering. Caller SQL is never sent
//! to PostgreSQL or Tegola. An explicit supported AST is emitted with fixed
//! operators, qualified trusted functions, quoted catalog identities, and
//! hexadecimal UTF-8 literals (including Tegola token-looking text).
use anyhow::{bail,ensure,Context,Result};
use sqlparser::{ast::*,dialect::PostgreSqlDialect,parser::Parser};
use std::collections::{BTreeMap,BTreeSet};

#[path="saved_select_metadata.rs"]
pub mod metadata;

const MAX_SQL:usize=16*1024;
const MAX_EMITTED:usize=64*1024;
const MAX_NODES:usize=2048;
const MAX_DEPTH:usize=32;
pub const MAX_TILE_ROWS:usize=20_001;
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct SelectContract{
    sql:String,
    relations:BTreeSet<(String,String)>,
    functions:BTreeSet<(String,String)>,
    postgis_schema:String,
}
#[derive(Clone,Debug,PartialEq,Eq,serde::Deserialize,serde::Serialize)]
pub enum ScalarType{String,Number,Boolean}
#[derive(Clone,Debug,PartialEq,Eq,serde::Deserialize,serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryContract{
    pub column:String,pub srid:u32,pub geometry_type:String,
    pub fields:BTreeMap<String,ScalarType>,
}
fn name(value:&str)->Result<String>{
    ensure!(!value.is_empty()&&value.len()<=63&&value.bytes().next().is_some_and(|c|c.is_ascii_alphabetic()||c==b'_')&&value.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_'),"invalid SQL identifier");
    Ok(value.to_owned())
}
fn ident(i:&Ident)->Result<String>{
    ensure!(i.quote_style.is_none()||i.quote_style==Some('"'),"invalid SQL identifier quote");
    name(&if i.quote_style.is_none(){i.value.to_ascii_lowercase()}else{i.value.clone()})
}
fn q(s:&str)->Result<String>{Ok(format!("\"{}\"",name(s)?))}
fn parts(n:&ObjectName)->Result<Vec<String>>{n.0.iter().map(|p|ident(p.as_ident().context("only fixed SQL identifiers")?)).collect()}
fn object(n:&ObjectName)->Result<String>{let p=parts(n)?;ensure!((1..=3).contains(&p.len()),"invalid SQL object name");p.iter().map(|s|q(s)).collect::<Result<Vec<_>>>().map(|v|v.join("."))}
fn text_literal(v:&str)->Result<String>{
    ensure!(v.len()<=4096&&!v.contains('\0'),"SQL text literal exceeds profile");
    Ok(format!("pg_catalog.convert_from(pg_catalog.decode('{}','hex'),'UTF8')",v.as_bytes().iter().map(|b|format!("{b:02x}")).collect::<String>()))
}
fn number(s:&str)->Result<String>{
    ensure!(!s.is_empty()&&s.len()<=40&&s.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'.'|b'e'|b'E'|b'+'|b'-'))&&s.parse::<f64>().is_ok_and(f64::is_finite),"invalid finite SQL number");
    Ok(s.to_owned())
}
fn wildcard_plain(o:&WildcardAdditionalOptions)->bool{o.opt_ilike.is_none()&&o.opt_exclude.is_none()&&o.opt_except.is_none()&&o.opt_replace.is_none()&&o.opt_rename.is_none()}
struct Lower<'a>{
    allowed:&'a BTreeSet<(String,String)>,postgis:&'a str,
    relations:BTreeSet<(String,String)>,functions:BTreeSet<(String,String)>,nodes:usize,
}
impl Lower<'_>{
    fn step(&mut self,d:usize)->Result<()>{self.nodes+=1;ensure!(d<=MAX_DEPTH&&self.nodes<=MAX_NODES,"SQL structure exceeds profile");Ok(())}
    fn exprs(&mut self,values:&[Expr],ctes:&BTreeSet<String>,d:usize)->Result<String>{ensure!(values.len()<=64,"SQL expression list exceeds profile");values.iter().map(|e|self.expr(e,ctes,d+1)).collect::<Result<Vec<_>>>().map(|v|v.join(", "))}
    fn expr(&mut self,e:&Expr,ctes:&BTreeSet<String>,d:usize)->Result<String>{
        self.step(d)?;
        Ok(match e{
            Expr::Identifier(i)=>q(&ident(i)?)?,
            Expr::CompoundIdentifier(ids)=>{ensure!((2..=3).contains(&ids.len()),"invalid column qualifier");ids.iter().map(|i|q(&ident(i)?)).collect::<Result<Vec<_>>>()?.join(".")},
            Expr::Value(v)=>match &v.value{Value::SingleQuotedString(s)=>text_literal(s)?,Value::Number(s,false)=>number(s)?,Value::Boolean(v)=>if *v{"TRUE".into()}else{"FALSE".into()},Value::Null=>"NULL".into(),_=>bail!("unsupported SQL literal or parameter")},
            Expr::Nested(v)=>format!("({})",self.expr(v,ctes,d+1)?),
            Expr::UnaryOp{op,expr}=>{let op=match op{UnaryOperator::Plus=>"+",UnaryOperator::Minus=>"-",UnaryOperator::Not=>"NOT ",_=>bail!("unsupported unary operator")};format!("({op}{})",self.expr(expr,ctes,d+1)?)},
            Expr::BinaryOp{left,op,right}=>{
                let op=match op{BinaryOperator::Plus=>"+",BinaryOperator::Minus=>"-",BinaryOperator::Multiply=>"*",BinaryOperator::Divide=>"/",BinaryOperator::Modulo=>"%",BinaryOperator::StringConcat=>"||",BinaryOperator::Gt=>">",BinaryOperator::Lt=>"<",BinaryOperator::GtEq=>">=",BinaryOperator::LtEq=>"<=",BinaryOperator::Eq=>"=",BinaryOperator::NotEq=>"<>",BinaryOperator::And=>"AND",BinaryOperator::Or=>"OR",BinaryOperator::PGOverlap=>"&&",BinaryOperator::Arrow=>"->",BinaryOperator::LongArrow=>"->>",_=>bail!("unsupported SQL binary operator")};
                format!("({} {op} {})",self.expr(left,ctes,d+1)?,self.expr(right,ctes,d+1)?)
            },
            Expr::IsNull(v)|Expr::IsNotNull(v)|Expr::IsTrue(v)|Expr::IsNotTrue(v)|Expr::IsFalse(v)|Expr::IsNotFalse(v)=>{
                let op=match e{Expr::IsNull(_)=>"IS NULL",Expr::IsNotNull(_)=>"IS NOT NULL",Expr::IsTrue(_)=>"IS TRUE",Expr::IsNotTrue(_)=>"IS NOT TRUE",Expr::IsFalse(_)=>"IS FALSE",_=>"IS NOT FALSE"};
                format!("({} {op})",self.expr(v,ctes,d+1)?)
            },
            Expr::IsDistinctFrom(a,b)|Expr::IsNotDistinctFrom(a,b)=>format!("({} IS {}DISTINCT FROM {})",self.expr(a,ctes,d+1)?,if matches!(e,Expr::IsNotDistinctFrom(..)){"NOT "}else{""},self.expr(b,ctes,d+1)?),
            Expr::InList{expr,list,negated}=>{ensure!(!list.is_empty(),"empty IN");format!("({} {}IN ({}))",self.expr(expr,ctes,d+1)?,if *negated{"NOT "}else{""},self.exprs(list,ctes,d+1)?)},
            Expr::InSubquery{expr,subquery,negated}=>format!("({} {}IN ({}))",self.expr(expr,ctes,d+1)?,if *negated{"NOT "}else{""},self.query(subquery,ctes,d+1)?),
            Expr::Between{expr,negated,low,high}=>format!("({} {}BETWEEN {} AND {})",self.expr(expr,ctes,d+1)?,if *negated{"NOT "}else{""},self.expr(low,ctes,d+1)?,self.expr(high,ctes,d+1)?),
            Expr::Like{negated,any,expr,pattern,escape_char}|Expr::ILike{negated,any,expr,pattern,escape_char}=>{
                ensure!(!any&&escape_char.is_none(),"unsupported LIKE modifier");
                format!("({} {}{} {})",self.expr(expr,ctes,d+1)?,if *negated{"NOT "}else{""},if matches!(e,Expr::ILike{..}){"ILIKE"}else{"LIKE"},self.expr(pattern,ctes,d+1)?)
            },
            Expr::Cast{kind,expr,data_type,format}=>{
                ensure!(matches!(kind,CastKind::Cast|CastKind::DoubleColon)&&format.is_none(),"unsupported CAST form");
                let t=data_type.to_string().to_ascii_lowercase();
                let t=match t.as_str(){"text"=>"pg_catalog.text","integer"|"int"=>"pg_catalog.int4","bigint"=>"pg_catalog.int8","smallint"=>"pg_catalog.int2","real"=>"pg_catalog.float4","double precision"=>"pg_catalog.float8","numeric"=>"pg_catalog.numeric","boolean"|"bool"=>"pg_catalog.bool","date"=>"pg_catalog.date","jsonb"=>"pg_catalog.jsonb",_=>bail!("unsupported CAST type")};
                format!("CAST({} AS {t})",self.expr(expr,ctes,d+1)?)
            },
            Expr::Case{operand,conditions,else_result,..}=>{
                ensure!((1..=32).contains(&conditions.len()),"CASE profile");
                let mut out=String::from("CASE");if let Some(v)=operand{out.push_str(&format!(" {}",self.expr(v,ctes,d+1)?));}
                for v in conditions{out.push_str(&format!(" WHEN {} THEN {}",self.expr(&v.condition,ctes,d+1)?,self.expr(&v.result,ctes,d+1)?));}
                if let Some(v)=else_result{out.push_str(&format!(" ELSE {}",self.expr(v,ctes,d+1)?));}out.push_str(" END");out
            },
            Expr::Exists{subquery,negated}=>format!("{}EXISTS ({})",if *negated{"NOT "}else{""},self.query(subquery,ctes,d+1)?),
            Expr::Subquery(v)=>format!("({})",self.query(v,ctes,d+1)?),
            Expr::Function(f)=>self.function(f,ctes,d+1)?,
            _=>bail!("SQL expression not supported by read-only spatial SELECT profile"),
        })
    }
    fn function(&mut self,f:&Function,ctes:&BTreeSet<String>,d:usize)->Result<String>{
        self.step(d)?;
        ensure!(!f.uses_odbc_syntax&&matches!(f.parameters,FunctionArguments::None)&&f.null_treatment.is_none()&&f.over.is_none()&&f.within_group.is_empty(),"unsupported SQL function modifiers");
        let p=parts(&f.name)?;ensure!((1..=2).contains(&p.len()),"invalid SQL function name");
        let n=p.last().unwrap().as_str();
        let special=matches!(n,"coalesce"|"nullif"|"greatest"|"least");
        let builtin=matches!(n,"count"|"sum"|"avg"|"min"|"max"|"abs"|"round"|"floor"|"ceil"|"lower"|"upper"|"length"|"btrim"|"left"|"right"|"concat"|"replace"|"substring"|"jsonb_extract_path_text");
        let spatial=matches!(n,"st_transform"|"st_setsrid"|"st_makepoint"|"st_geomfromtext"|"st_centroid"|"st_pointonsurface"|"st_buffer"|"st_intersection"|"st_union"|"st_simplify"|"st_simplifypreservetopology"|"st_collect"|"st_multi"|"st_makevalid"|"st_area"|"st_length"|"st_intersects"|"st_within"|"st_contains"|"st_dwithin"|"st_distance"|"st_x"|"st_y"|"st_srid"|"st_ndims"|"st_npoints"|"st_isempty"|"st_geometrytype");
        ensure!(special||builtin||spatial,"function not approved for read-only spatial SELECT");
        let schema=if spatial{self.postgis}else{"pg_catalog"};
        ensure!(p.len()==1||!special&&p[0]==schema,"SQL function schema is not approved");
        let FunctionArguments::List(args)=&f.args else{bail!("function arguments required")};
        ensure!(args.args.len()<=16&&args.clauses.is_empty(),"unsupported function arguments");
        if matches!(n,"st_transform"|"st_setsrid"){
            ensure!(args.args.len()==2&&matches!(&args.args[1],FunctionArg::Unnamed(FunctionArgExpr::Expr(Expr::Value(v))) if matches!(&v.value,Value::Number(t,false) if t.parse::<u32>().is_ok_and(|v|(1..=999999).contains(&v)))),"spatial CRS must be literal numeric SRID");
        }
        let mut a=Vec::new();for arg in &args.args{match arg{
            FunctionArg::Unnamed(FunctionArgExpr::Expr(v))=>a.push(self.expr(v,ctes,d+1)?),
            FunctionArg::Unnamed(FunctionArgExpr::Wildcard) if n=="count"&&args.args.len()==1=>a.push("*".into()),
            _=>bail!("unsupported function argument"),
        }}
        let mut out=if special{n.to_ascii_uppercase()}else{self.functions.insert((schema.into(),n.into()));format!("{}.{}",q(schema)?,q(n)?)};
        let distinct=match args.duplicate_treatment{None=>"",Some(DuplicateTreatment::Distinct)=>"DISTINCT ",Some(DuplicateTreatment::All)=>"ALL "};
        out.push_str(&format!("({distinct}{})",a.join(", ")));
        if let Some(v)=&f.filter{out.push_str(&format!(" FILTER (WHERE {})",self.expr(v,ctes,d+1)?));}
        Ok(out)
    }
    fn alias(a:&TableAlias)->Result<String>{ensure!(a.columns.is_empty(),"SQL alias column lists unsupported");q(&ident(&a.name)?)}
    fn relation(&mut self,t:&TableFactor,ctes:&BTreeSet<String>,d:usize)->Result<String>{
        self.step(d)?;
        Ok(match t{
            TableFactor::Table{name,alias,args,with_hints,version,with_ordinality,partitions,json_path,sample,index_hints}=>{
                ensure!(args.is_none()&&with_hints.is_empty()&&version.is_none()&&!*with_ordinality&&partitions.is_empty()&&json_path.is_none()&&sample.is_none()&&index_hints.is_empty(),"table functions/modifiers not supported");
                let p=parts(name)?;
                let mut out=if p.len()==1&&ctes.contains(&p[0]){q(&p[0])?}else{
                    ensure!(p.len()==2&&self.allowed.contains(&(p[0].clone(),p[1].clone())),"relation not approved by selected source catalog");
                    self.relations.insert((p[0].clone(),p[1].clone()));format!("{}.{}",q(&p[0])?,q(&p[1])?)
                };
                if let Some(a)=alias{out.push_str(&format!(" AS {}",Self::alias(a)?));}out
            },
            TableFactor::Derived{lateral,subquery,alias}=>{
                ensure!(!lateral,"LATERAL not supported by bounded profile");
                format!("({}) AS {}",self.query(subquery,ctes,d+1)?,Self::alias(alias.as_ref().context("derived table alias required")?)?)
            },
            _=>bail!("unsupported SQL relation"),
        })
    }
    fn select(&mut self,s:&Select,ctes:&BTreeSet<String>,d:usize)->Result<String>{
        self.step(d)?;
        ensure!(s.flavor==SelectFlavor::Standard&&s.top.is_none()&&s.exclude.is_none()&&s.into.is_none()&&s.lateral_views.is_empty()&&s.prewhere.is_none()&&s.cluster_by.is_empty()&&s.distribute_by.is_empty()&&s.sort_by.is_empty()&&s.named_window.is_empty()&&s.qualify.is_none()&&s.value_table_mode.is_none()&&s.connect_by.is_none(),"unsupported SELECT clause");
        ensure!((1..=64).contains(&s.projection.len())&&s.from.len()<=1,"SELECT projection/FROM exceeds profile");
        let distinct=match &s.distinct{None=>String::new(),Some(Distinct::Distinct)=>"DISTINCT ".into(),Some(Distinct::On(v))=>format!("DISTINCT ON ({}) ",self.exprs(v,ctes,d+1)?)};
        let mut p=Vec::new();for item in &s.projection{p.push(match item{
            SelectItem::UnnamedExpr(e)=>self.expr(e,ctes,d+1)?,
            SelectItem::ExprWithAlias{expr,alias}=>format!("{} AS {}",self.expr(expr,ctes,d+1)?,q(&ident(alias)?)?),
            SelectItem::Wildcard(o) if wildcard_plain(o)=>"*".into(),
            SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(n),o) if wildcard_plain(o)=>format!("{}.*",object(n)?),
            _=>bail!("unsupported SELECT wildcard modifiers"),
        });}
        let mut out=format!("SELECT {distinct}{}",p.join(", "));
        if let Some(t)=s.from.first(){
            ensure!(t.joins.len()<=8,"join count exceeds profile");
            out.push_str(&format!(" FROM {}",self.relation(&t.relation,ctes,d+1)?));
            for j in &t.joins{
                ensure!(!j.global,"unsupported JOIN modifier");
                let (kind,constraint)=match &j.join_operator{JoinOperator::Join(c)|JoinOperator::Inner(c)=>("JOIN",c),JoinOperator::Left(c)|JoinOperator::LeftOuter(c)=>("LEFT JOIN",c),JoinOperator::Right(c)|JoinOperator::RightOuter(c)=>("RIGHT JOIN",c),JoinOperator::FullOuter(c)=>("FULL JOIN",c),_=>bail!("unsupported or unbounded JOIN type")};
                let condition=match constraint{JoinConstraint::On(e)=>format!(" ON {}",self.expr(e,ctes,d+1)?),JoinConstraint::Using(v)=>{ensure!((1..=16).contains(&v.len()),"JOIN USING profile");let cols=v.iter().map(|n|{let p=parts(n)?;ensure!(p.len()==1,"invalid JOIN USING column");q(&p[0])}).collect::<Result<Vec<_>>>()?;format!(" USING ({})",cols.join(", "))},_=>bail!("explicit JOIN predicate required")};
                out.push_str(&format!(" {kind} {}{condition}",self.relation(&j.relation,ctes,d+1)?));
            }
        }
        if let Some(v)=&s.selection{out.push_str(&format!(" WHERE {}",self.expr(v,ctes,d+1)?));}
        match &s.group_by{GroupByExpr::Expressions(v,mods) if mods.is_empty()=>if !v.is_empty(){out.push_str(&format!(" GROUP BY {}",self.exprs(v,ctes,d+1)?));},_=>bail!("unsupported GROUP BY modifier")}
        if let Some(v)=&s.having{out.push_str(&format!(" HAVING {}",self.expr(v,ctes,d+1)?));}Ok(out)
    }
    fn set(&mut self,s:&SetExpr,ctes:&BTreeSet<String>,d:usize)->Result<String>{
        self.step(d)?;
        Ok(match s{
            SetExpr::Select(v)=>self.select(v,ctes,d+1)?,
            SetExpr::Query(v)=>format!("({})",self.query(v,ctes,d+1)?),
            SetExpr::SetOperation{op,set_quantifier,left,right}=>{
                ensure!(matches!(op,SetOperator::Union|SetOperator::Except|SetOperator::Intersect)&&matches!(set_quantifier,SetQuantifier::All|SetQuantifier::Distinct|SetQuantifier::None),"unsupported set operation");
                format!("({}) {op} {set_quantifier} ({})",self.set(left,ctes,d+1)?,self.set(right,ctes,d+1)?)
            },
            _=>bail!("only read-only SELECT/set expressions"),
        })
    }
    fn query(&mut self,v:&Query,outer:&BTreeSet<String>,d:usize)->Result<String>{
        self.step(d)?;
        ensure!(v.fetch.is_none()&&v.locks.is_empty()&&v.for_clause.is_none()&&v.settings.is_none()&&v.format_clause.is_none()&&v.pipe_operators.is_empty(),"unsupported query clause");
        let mut ctes=outer.clone();let mut prefix=String::new();
        if let Some(w)=&v.with{
            ensure!(!w.recursive&&(1..=8).contains(&w.cte_tables.len()),"nonrecursive bounded CTEs required");
            let mut list=Vec::new();for c in &w.cte_tables{
                ensure!(c.from.is_none()&&c.materialized.is_none(),"unsupported CTE modifier");
                let id=ident(&c.alias.name)?;ensure!(!ctes.contains(&id),"duplicate/shadowed CTE");
                let sql=self.query(&c.query,&ctes,d+1)?;list.push(format!("{} AS ({sql})",Self::alias(&c.alias)?));ctes.insert(id);
            }prefix=format!("WITH {} ",list.join(", "));
        }
        let mut out=prefix+self.set(&v.body,&ctes,d+1)?.as_str();
        if let Some(o)=&v.order_by{
            ensure!(o.interpolate.is_none(),"unsupported ORDER BY modifier");
            let OrderByKind::Expressions(items)=&o.kind else{bail!("unsupported ORDER BY")};
            ensure!((1..=16).contains(&items.len()),"ORDER BY profile");
            let list=items.iter().map(|i|{ensure!(i.with_fill.is_none(),"unsupported ORDER BY WITH FILL");Ok(format!("{}{}",self.expr(&i.expr,&ctes,d+1)?,i.options))}).collect::<Result<Vec<_>>>()?;
            out.push_str(&format!(" ORDER BY {}",list.join(", ")));
        }
        if let Some(limit)=&v.limit_clause{
            ensure!(v.order_by.is_some(),"global LIMIT/OFFSET requires explicit deterministic ORDER BY");
            let LimitClause::LimitOffset{limit,offset,limit_by}=limit else{bail!("unsupported LIMIT form")};
            ensure!(limit_by.is_empty(),"unsupported LIMIT BY");
            let constant=|e:&Expr|->Result<u64>{let Expr::Value(v)=e else{bail!("LIMIT/OFFSET must be a nonnegative literal")};let Value::Number(s,false)=&v.value else{bail!("LIMIT/OFFSET literal required")};let v=s.parse::<u64>()?;ensure!(v<=1_000_000,"LIMIT/OFFSET exceeds profile");Ok(v)};
            if let Some(n)=limit{out.push_str(&format!(" LIMIT {}",constant(n)?));}
            if let Some(o)=offset{out.push_str(&format!(" OFFSET {}",constant(&o.value)?));}
        }
        ensure!(out.len()<=MAX_EMITTED,"canonical SQL exceeds profile");Ok(out)
    }
}
pub fn compile_select(input:&str,allowed:&BTreeSet<(String,String)>,postgis_schema:&str)->Result<SelectContract>{
    ensure!(!input.trim().is_empty()&&input.len()<=MAX_SQL&&!input.contains('\0'),"SQL exceeds bounded SELECT profile");
    ensure!(!allowed.is_empty()&&allowed.len()<=128,"source catalog relation budget");
    for (s,t) in allowed{ensure!(name(s).is_ok()&&name(t).is_ok()&&s!="information_schema"&&!s.starts_with("pg_"),"system or malformed source relation");}
    ensure!(name(postgis_schema).is_ok()&&!postgis_schema.starts_with("pg_")&&postgis_schema!="information_schema","invalid trusted PostGIS schema");
    let stmts=Parser::new(&PostgreSqlDialect{}).with_recursion_limit(64).try_with_sql(input).and_then(|mut p|p.parse_statements()).map_err(|_|anyhow::anyhow!("invalid PostgreSQL SELECT syntax"))?;
    ensure!(stmts.len()==1,"exactly one SELECT required");let Statement::Query(query)=&stmts[0]else{bail!("only read-only SELECT supported")};
    let mut lower=Lower{allowed,postgis:postgis_schema,relations:BTreeSet::new(),functions:BTreeSet::new(),nodes:0};
    let sql=lower.query(query,&BTreeSet::new(),0)?;
    ensure!(!lower.relations.is_empty()&&!sql.contains('!')&&!sql.contains(';'),"query requires authorized source and token-safe canonical form");
    Ok(SelectContract{sql,relations:lower.relations,functions:lower.functions,postgis_schema:postgis_schema.to_owned()})
}
impl GeometryContract{
    pub fn validate(&self)->Result<()>{
        name(&self.column)?;ensure!(matches!(self.srid,3857|4326)&&matches!(self.geometry_type.as_str(),"Point"|"MultiPoint"|"LineString"|"MultiLineString"|"Polygon"|"MultiPolygon")&&self.fields.len()<=32,"unsupported geometry/output contract");
        for field in self.fields.keys(){name(field)?;ensure!(field!=&self.column&&field!="geom"&&!field.starts_with("__rms_"),"reserved/duplicate exposed output field");}Ok(())
    }
    /// Execute a previously verified native projection without MVT encoding,
    /// clipping or persistent caches. All caller predicates are typed, and
    /// WKB count/size are bounded before any feature payload leaves PostGIS.
    pub async fn read_native(&self,client:&mut tokio_postgres::Client,select:&SelectContract,verified:&metadata::VerifiedSelect,filter:Option<&crate::catalog::FilterExpr>,bbox:[f64;4])->Result<crate::sources::PostgisTileData>{
        use tokio_postgres::types::ToSql;
        use crate::source_failure::{SourceFailure,SourceFailureKind,DriverPhase,driver_failure};
        self.validate()?;
        ensure!(select.postgis_schema==verified.postgis_schema&&self.fields==verified.fields,"saved SELECT authority differs");
        let [x0,y0,x1,y1]=bbox;
        ensure!(bbox.iter().all(|v|v.is_finite())&&x0<x1&&y0<y1&&x0>=-180.&&x1<=180.&&y0>=-90.&&y1<=90.,"invalid direct SQL view bounds");
        let p=q(&verified.postgis_schema)?;
        let g=format!("CAST(t.{} AS {p}.geometry({},{}))",q(&self.column)?,self.geometry_type,self.srid);
        let bounds=format!("{p}.st_transform({p}.st_makeenvelope($1::float8,$2::float8,$3::float8,$4::float8,4326),{})",self.srid);
        let schema=crate::catalog::saved_query_output_metadata(self,verified)?;
        let compiled=filter.map(|f|crate::catalog::compile_filter(f,&schema,5)).transpose()?;
        let pred=compiled.as_ref().map(|f|format!(" AND ({})",f.predicate)).unwrap_or_default();
        let fields=self.fields.keys().map(|f|Ok(format!("'{f}',t.{}",q(f)?))).collect::<Result<Vec<_>>>()?.join(",");
        let properties=if fields.is_empty(){"'{}'::jsonb".to_owned()}else{format!("pg_catalog.jsonb_build_object({fields})")};
        let count_limit=MAX_TILE_ROWS as i64;let byte_limit=32*1024*1024-1024;
        // Never clip or quantize the native geometry; typmod enforces declared
        // geometry/SRID/2D and the byte sentinel rejects the entire result.
        let sql=format!("WITH selected AS MATERIALIZED(SELECT {p}.st_asbinary({p}.st_transform({g},4326),'NDR') AS wkb,({properties})::text AS props FROM ({}) AS t WHERE {g} IS NOT NULL AND NOT {p}.st_isempty({g}) AND {g} && {bounds}{pred} LIMIT {count_limit}), stats AS (SELECT count(*)::bigint AS n,coalesce(sum(octet_length(wkb)::bigint+octet_length(props)+64),0)::bigint AS total FROM selected) SELECT stats.n,stats.total,selected.wkb,selected.props,ARRAY[]::bool[] FROM stats LEFT JOIN selected ON stats.n < {count_limit} AND stats.total <= {byte_limit}",select.sql);
        let mut args:Vec<&(dyn ToSql+Sync)>=vec![&x0,&y0,&x1,&y1];
        if let Some(compiled)=&compiled{args.extend(compiled.parameters.iter().map(|v|v.as_sql()));}
        let tx=client.build_transaction().read_only(true).start().await.map_err(|e|driver_failure(e,DriverPhase::Query,"direct saved SELECT transaction unavailable"))?;
        tx.batch_execute(&format!("SET LOCAL statement_timeout='5s'; SET LOCAL lock_timeout='2s'; SET LOCAL work_mem='4MB'; SET LOCAL standard_conforming_strings=on; SET LOCAL search_path=pg_catalog,{p};")).await.map_err(|e|driver_failure(e,DriverPhase::Query,"direct saved SELECT transaction setup unavailable"))?;
        let stage=crate::observability::Stage::start("postgis_query");
        let rows=tx.query(&sql,&args).await.map_err(|e|driver_failure(e,DriverPhase::Query,"direct saved SELECT query failed"))?;
        stage.finish("ok");
        let (data,_)=crate::sources::decode_binary_rows(&rows,count_limit,byte_limit,0,self.srid as i32).ok_or(SourceFailure(SourceFailureKind::FeatureBudget))?;
        tx.commit().await.map_err(|e|driver_failure(e,DriverPhase::Query,"direct saved SELECT completion failed"))?;
        Ok(data)
    }
    /// Spatial query is wrapped only around compiler-generated SELECT. The
    /// output limit is a **sentinel** one row beyond existing MVT feature
    /// admission; it must never be treated as partial successful output.
    pub fn tile_sql(&self,select:&SelectContract,postgis:&str)->Result<String>{self.tile_sql_with_predicate(select,postgis,None)}
    pub fn tile_sql_with_filter(&self,select:&SelectContract,verified:&metadata::VerifiedSelect,filter:Option<&crate::catalog::FilterExpr>)->Result<String>{
        use crate::catalog::{self,BoundValue};
        let predicate=if let Some(filter)=filter{
            let schema=catalog::saved_query_output_metadata(self,verified)?;
            let compiled=catalog::compile_filter(filter,&schema,1)?;
            let mut out=String::new();let bytes=compiled.predicate.as_bytes();let mut i=0;
            while i<bytes.len(){
                if bytes[i]!=b'$'{out.push(bytes[i] as char);i+=1;continue}
                let begin=i+1;i=begin;while i<bytes.len()&&bytes[i].is_ascii_digit(){i+=1;}
                ensure!(i>begin,"unexpected saved SELECT filter parameter");
                let n:usize=std::str::from_utf8(&bytes[begin..i])?.parse()?;ensure!(n>0,"invalid saved SELECT filter parameter");
                let value=compiled.parameters.get(n-1).context("invalid saved SELECT filter parameter")?;
                let text=match value{BoundValue::Integer(v)=>v.to_string(),BoundValue::Number(v)=>v.to_string(),BoundValue::Numeric(v)|BoundValue::Text(v)|BoundValue::Uuid(v)=>v.clone(),BoundValue::Bool(v)=>v.to_string()};
                out.push_str(&text_literal(&text)?);
            }
            Some(out)
        }else{None};
        self.tile_sql_with_predicate(select,&verified.postgis_schema,predicate.as_deref())
    }
    fn tile_sql_with_predicate(&self,select:&SelectContract,postgis:&str,predicate:Option<&str>)->Result<String>{
        self.validate()?;ensure!(select.postgis_schema==postgis,"query PostGIS authority differs from compiled contract");let p=q(postgis)?;let source_geom=format!("t.{}",q(&self.column)?);
        // Enforce declared two-dimensional type/SRID before spatial
        // comparison, not only after clipping: a wrongly labelled row
        // cannot quietly disappear because its coordinate space differs.
        let g=format!("CAST({source_geom} AS {p}.geometry({},{}))",self.geometry_type,self.srid);
        let projected=if self.srid==3857{g.clone()}else{format!("{p}.st_transform({g},3857)")};
        let bbox=if self.srid==3857{format!("{p}.st_expand(!BBOX!,!PIXEL_WIDTH!*64)")}else{format!("{p}.st_transform({p}.st_expand(!BBOX!,!PIXEL_WIDTH!*64),4326)")};
        let guard=format!("{p}.st_srid({g})={} AND {p}.st_ndims({g})=2 AND {p}.geometrytype({g})='{}'",self.srid,self.geometry_type.to_ascii_uppercase());
        // Dynamic invalid WKT branch is deliberately not a constant fold.
        let geom=format!("CASE WHEN {guard} THEN {p}.st_asmvtgeom({projected},{p}.st_tileenvelope(!Z!,!X!,!Y!),4096,1024,true) ELSE {p}.st_geomfromtext('invalid source geometry ' || {p}.st_srid({g})::text) END");
        let fields=self.fields.iter().map(|(f,kind)|{let col=q(f)?;Ok(if *kind==ScalarType::String{format!(", CAST(t.{col} AS pg_catalog.text) AS {col}")}else{format!(", t.{col}")})}).collect::<Result<Vec<_>>>()?.join("");
        let predicate=predicate.map(|p|format!(" AND ({p})")).unwrap_or_default();
        Ok(format!("SELECT * FROM (SELECT {geom} AS geom{fields} FROM ({}) AS t WHERE {g} IS NOT NULL AND {g} && {bbox}{predicate}) AS clipped WHERE geom IS NOT NULL AND NOT {p}.st_isempty(geom) LIMIT {MAX_TILE_ROWS}",select.sql))
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn allowed()->BTreeSet<(String,String)>{BTreeSet::from([("map_tile_test".into(),"tegola_points".into()),("map_tile_test".into(),"tegola_polygons".into())])}
    #[test]fn lower_join_cte_calculation_and_token_literals(){
        let sql="WITH places AS (SELECT p.geom,p.rank,p.name FROM map_tile_test.tegola_points p WHERE p.active) SELECT places.geom AS shape, CASE WHEN places.rank > 1 THEN upper(places.name) ELSE '!BBOX!; --' END AS title, places.rank * 2 AS score FROM places JOIN map_tile_test.tegola_polygons a ON ST_Intersects(places.geom,a.geom) WHERE a.active";
        let c=compile_select(sql,&allowed(),"public").unwrap();
        assert_eq!(c.relations.len(),2);assert!(c.functions.contains(&("public".into(),"st_intersects".into())));
        assert!(c.sql.contains("\"public\".\"st_intersects\"")&&c.sql.contains("pg_catalog.decode('2142424f58213b202d2d','hex')"));
        assert!(!c.sql.contains('!')&&!c.sql.contains(';'));
        let contract=GeometryContract{column:"shape".into(),srid:3857,geometry_type:"Point".into(),fields:BTreeMap::from([("title".into(),ScalarType::String),("score".into(),ScalarType::Number)])};
        let q=contract.tile_sql(&c,"public").unwrap();assert!(contract.tile_sql(&c,"untrusted_schema").is_err());assert!(q.contains("LIMIT 20001")&&q.contains("!BBOX!")&&q.contains("st_ndims"));
        if std::env::var("RMS_SELECT_PRINT").as_deref()==Ok("1"){println!("LOWERED_QUERY={}",c.sql);println!("TILE_QUERY={q}");}
    }
    #[test]fn reject_dml_volatile_system_relations_and_unapproved_functions(){
        for sql in [
            "DELETE FROM map_tile_test.tegola_points",
            "SELECT * FROM map_tile_test.tegola_points; SELECT 1",
            "SELECT * INTO public.copy FROM map_tile_test.tegola_points",
            "WITH x AS (DELETE FROM map_tile_test.tegola_points RETURNING *) SELECT * FROM x",
            "SELECT pg_sleep(1),geom FROM map_tile_test.tegola_points",
            "SELECT public.upper(name),geom FROM map_tile_test.tegola_points",
            "SELECT ST_Transform(geom,'+proj=longlat') FROM map_tile_test.tegola_points",
            "SELECT * FROM pg_catalog.pg_shadow",
            "SELECT * FROM map_tile_test.tegola_points p CROSS JOIN map_tile_test.tegola_polygons a",
            "SELECT geom FROM map_tile_test.tegola_points FOR UPDATE",
            "SELECT geom FROM map_tile_test.tegola_points LIMIT 10",
            "SELECT geom FROM map_tile_test.tegola_points WHERE EXISTS (SELECT 1 FROM private.secret)",
            "SELECT geom::public.evil FROM map_tile_test.tegola_points",
        ]{assert!(compile_select(sql,&allowed(),"public").is_err(),"{sql}");}
    }
    #[test]fn allow_spatial_aggregates_and_bounded_subqueries(){
        let sql="SELECT ST_Collect(q.geom) AS shape, count(*) AS total FROM (SELECT geom FROM map_tile_test.tegola_points WHERE active UNION ALL SELECT ST_Centroid(geom) AS geom FROM map_tile_test.tegola_polygons WHERE active) q";
        assert!(compile_select(sql,&allowed(),"public").is_ok());
    }
}
