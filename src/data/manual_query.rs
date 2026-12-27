//! SQL-WHERE editor: parse PostgreSQL dialect syntax and LOWER a deliberately
//! small, read-only SELECT subset to the SAME typed catalog filter. Never
//! execute, interpolate or even reserialize caller SQL to the database.
use crate::catalog::{FilterExpr as F, TableRef};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use sqlparser::{
    ast::{BinaryOperator as B,Expr,GroupByExpr,Ident,ObjectName,Query,SelectFlavor,SelectItem,SelectItemQualifiedWildcardKind,SetExpr,Statement,TableFactor,UnaryOperator as U,Value as V,WildcardAdditionalOptions},
    dialect::PostgreSqlDialect, parser::Parser,
};

const MAX_SQL:usize=8192;
fn ident(i:&Ident)->Result<String>{
    ensure!(i.quote_style.is_none()||i.quote_style==Some('"'),"unsupported identifier quote");
    let name=if i.quote_style.is_none(){i.value.to_ascii_lowercase()}else{i.value.clone()};
    let mut chars=name.chars();
    ensure!(name.len()<=63&&matches!(chars.next(),Some(c)if c.is_ascii_alphabetic()||c=='_')&&chars.all(|c|c.is_ascii_alphanumeric()||c=='_'),"invalid SQL identifier");
    Ok(name)
}
fn relation(name:&ObjectName)->Result<Vec<String>>{
    name.0.iter().map(|p|ident(p.as_ident().context("only fixed table identifiers are supported")?)).collect()
}
fn column(e:&Expr,qualifier:&str)->Result<String>{
    match e {
        Expr::Identifier(i)=>ident(i),
        Expr::CompoundIdentifier(ids) if ids.len()==2=>{
            ensure!(ident(&ids[0])?==qualifier,"column qualifier does not match selected table alias");ident(&ids[1])
        },
        _=>bail!("only scalar catalog column references are supported"),
    }
}
fn decimal_identity(text:&str)->Option<(bool,String,i32)>{
    let (mantissa,exponent)=text.split_once(['e','E']).map_or(Some((text,0)),|(a,b)|Some((a,b.parse::<i32>().ok()?)))?;
    let (negative,mantissa)=mantissa.strip_prefix('-').map_or((false,mantissa),|v|(true,v));
    let (whole,fraction)=mantissa.split_once('.').unwrap_or((mantissa,""));
    let combined=format!("{whole}{fraction}");
    if !combined.bytes().all(|b|b.is_ascii_digit()){return None;}
    let digits=combined.trim_start_matches('0');
    if digits.is_empty(){return Some((false,"0".into(),0));}
    let normalized=digits.trim_end_matches('0');
    let exponent=exponent.checked_sub(i32::try_from(fraction.len()).ok()?)?.checked_add(i32::try_from(digits.len()-normalized.len()).ok()?)?;
    Some((negative,normalized.into(),exponent))
}
fn number(s:&str)->Result<Value>{
    let value:Value=serde_json::from_str(s).context("use a finite standard decimal number")?;
    ensure!(value.is_number(),"number required");
    ensure!(decimal_identity(s).is_some()&&decimal_identity(s)==decimal_identity(&value.to_string()),"decimal value cannot be represented without rounding");
    // All values cross browser JSON before activation. Never silently round
    // large integer IDs.
    if let Some(i)=value.as_i64(){ensure!(i.unsigned_abs()<=9_007_199_254_740_991,"integer outside exact browser range");}
    if let Some(i)=value.as_u64(){ensure!(i<=9_007_199_254_740_991,"integer outside exact browser range");}
    if let Some(i)=value.as_f64(){ensure!(i.is_finite()&&!(i.fract()==0.&&i.abs()>9_007_199_254_740_991.0),"number outside exact browser range");}
    Ok(value)
}
fn literal(e:&Expr)->Result<Value>{
    match e{
        Expr::Value(v)=>match &v.value{
            V::SingleQuotedString(s)=>Ok(json!(s)),
            V::Boolean(b)=>Ok(json!(b)),
            V::Number(s,false)=>number(s),
            _=>bail!("use only quoted text, numbers or booleans; NULL uses IS NULL"),
        },
        Expr::UnaryOp{op:U::Minus|U::Plus,expr}=>{
            let Expr::Value(v)=expr.as_ref()else{bail!("use a literal number");};
            let V::Number(s,false)=&v.value else{bail!("use a literal number");};
            let negative=matches!(e,Expr::UnaryOp{op:U::Minus,..});
            number(&format!("{}{s}",if negative{"-"}else{""}))
        },
        _=>bail!("computed values, functions, subqueries and parameters are not supported"),
    }
}
fn group(values:Vec<F>,or:bool)->F{
    let mut children=Vec::new();
    for child in values{match child{
        F::And{children:c}if !or=>children.extend(c),
        F::Or{children:c}if or=>children.extend(c),
        v=>children.push(v),
    }}
    if children.len()==1{return children.pop().unwrap();}
    if or{F::Or{children}}else{F::And{children}}
}
fn compare(column:String,value:Value,op:&B,negate:bool)->Result<F>{
    Ok(match (op,negate){
        (B::Eq,false)|(B::NotEq,true)=>F::Eq{column,value},
        (B::NotEq,false)|(B::Eq,true)=>F::Ne{column,value},
        (B::Lt,false)|(B::GtEq,true)=>F::Lt{column,value},
        (B::LtEq,false)|(B::Gt,true)=>F::Lte{column,value},
        (B::Gt,false)|(B::LtEq,true)=>F::Gt{column,value},
        (B::GtEq,false)|(B::Lt,true)=>F::Gte{column,value},
        _=>bail!("unsupported comparison operator"),
    })
}
fn lower(e:&Expr,qualifier:&str,negate:bool)->Result<F>{
    Ok(match e{
        Expr::Nested(inner)=>lower(inner,qualifier,negate)?,
        Expr::UnaryOp{op:U::Not,expr}=>lower(expr,qualifier,!negate)?,
        Expr::BinaryOp{left,op:B::And|B::Or,right}=>{
            let or=matches!(e,Expr::BinaryOp{op:B::Or,..})^negate;
            group(vec![lower(left,qualifier,negate)?,lower(right,qualifier,negate)?],or)
        }
        Expr::BinaryOp{left,op,right}=>compare(column(left,qualifier)?,literal(right)?,op,negate)?,
        Expr::IsNull(c)|Expr::IsNotNull(c)=>{
            let column=column(c,qualifier)?;
            if matches!(e,Expr::IsNotNull(_))^negate{F::IsNotNull{column}}else{F::IsNull{column}}
        }
        Expr::InList{expr,list,negated}=>{
            ensure!((1..=32).contains(&list.len()),"IN allows 1..32 literal values");
            let col=column(expr,qualifier)?;let not=*negated^negate;
            let children=list.iter().map(|v|compare(col.clone(),literal(v)?,&B::Eq,not)).collect::<Result<Vec<_>>>()?;
            group(children,!not)
        }
        Expr::Between{expr,negated,low,high}=>{
            let col=column(expr,qualifier)?;let not=*negated^negate;
            group(vec![compare(col.clone(),literal(low)?,&B::GtEq,not)?,compare(col,literal(high)?,&B::LtEq,not)?],not)
        }
        Expr::Identifier(_)|Expr::CompoundIdentifier(_)=>F::Eq{column:column(e,qualifier)?,value:json!(!negate)},
        _=>bail!("unsupported SQL expression; use comparisons, AND, OR, NOT, IN, BETWEEN, IS NULL"),
    })
}
fn wildcard_options(v:&WildcardAdditionalOptions)->bool{
    v.opt_ilike.is_none()&&v.opt_exclude.is_none()&&v.opt_except.is_none()&&v.opt_replace.is_none()&&v.opt_rename.is_none()
}
/// A plain SELECT * FROM one explicitly named relation, optionally aliased.
fn select(query:&Query,expected:&[String])->Result<Option<F>>{
    ensure!(query.order_by.is_none()&&query.limit_clause.is_none()&&query.fetch.is_none()&&query.locks.is_empty()&&query.for_clause.is_none()&&query.settings.is_none()&&query.format_clause.is_none()&&query.pipe_operators.is_empty(),"ORDER/LIMIT, locking and other SQL clauses are not supported");
    let SetExpr::Select(s)=query.body.as_ref()else{bail!("only SELECT from one table is supported");};
    ensure!(s.flavor==SelectFlavor::Standard&&s.distinct.is_none()&&s.top.is_none()&&s.exclude.is_none()&&s.into.is_none()&&s.lateral_views.is_empty()&&s.prewhere.is_none()&&matches!(&s.group_by,GroupByExpr::Expressions(e,m) if e.is_empty()&&m.is_empty())&&s.cluster_by.is_empty()&&s.distribute_by.is_empty()&&s.sort_by.is_empty()&&s.having.is_none()&&s.named_window.is_empty()&&s.qualify.is_none()&&s.value_table_mode.is_none()&&s.connect_by.is_none(),"unsupported SELECT clause");
    ensure!(s.from.len()==1&&s.from[0].joins.is_empty(),"only the selected catalog table, no JOIN");
    let TableFactor::Table{name,alias,args,with_hints,version,with_ordinality,partitions,json_path,sample,index_hints}=&s.from[0].relation else{bail!("only the selected catalog table");};
    ensure!(args.is_none()&&with_hints.is_empty()&&version.is_none()&&!*with_ordinality&&partitions.is_empty()&&json_path.is_none()&&sample.is_none()&&index_hints.is_empty(),"table functions and modifiers not supported");
    ensure!(relation(name)?==expected,"SQL relation must match the selected catalog table");
    let qualifier=if let Some(a)=alias{
        ensure!(a.columns.is_empty(),"column alias lists are unsupported");ident(&a.name)?
    }else{expected.last().context("selected table missing")?.clone()};
    ensure!(s.projection.len()==1,"SELECT * keeps the catalog geometry and attributes");
    match &s.projection[0]{
        SelectItem::Wildcard(options)if wildcard_options(options)=>(),
        SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(name),options)if wildcard_options(options)&&relation(name)?==[qualifier.clone()]=>(),
        _=>bail!("SELECT * keeps the catalog geometry and attributes"),
    }
    s.selection.as_ref().map(|e|lower(e,&qualifier,false)).transpose()
}
pub fn parse(sql:&str,table:&TableRef)->Result<Option<F>>{
    ensure!(!matches!(table.schema.as_str(),"information_schema"|"pg_catalog")&&!table.schema.starts_with("pg_"),"system schema is not supported");
    ensure!(!sql.trim().is_empty()&&sql.len()<=MAX_SQL&&!sql.contains('\0'),"SQL must be 1..8192 bytes");
    let statements=Parser::new(&PostgreSqlDialect{}).with_recursion_limit(64).try_with_sql(sql).and_then(|mut p|p.parse_statements()).map_err(|_|anyhow::anyhow!("invalid PostgreSQL SELECT syntax"))?;
    ensure!(statements.len()==1,"exactly one SELECT required");
    let Statement::Query(q)=&statements[0]else{bail!("only read-only SELECT is supported");};
    // An optional one-level, non-recursive CTE is just a named row-selection
    // of the same approved table. Flatten both WHERE predicates; CTE data
    // modification, nested CTE, computed columns, aggregates and joins fail.
    let expected=vec![table.schema.clone(),table.table.clone()];
    let filter=if let Some(w)=&q.with{
        ensure!(!w.recursive&&w.cte_tables.len()==1,"only one nonrecursive read-only CTE supported");
        let c=&w.cte_tables[0];
        ensure!(c.alias.columns.is_empty()&&c.from.is_none()&&c.query.with.is_none(),"unsupported CTE form");
        let alias=ident(&c.alias.name)?;
        let inner=select(&c.query,&expected)?;
        let outer=select(q,&[alias])?;
        match (inner,outer){(Some(a),Some(b))=>Some(group(vec![a,b],false)),(a,b)=>a.or(b)}
    }else{select(q,&expected)?};
    if let Some(f)=&filter{f.validate()?;}
    Ok(filter)
}
#[cfg(test)]
mod tests{
    use super::*;
    fn table()->TableRef{TableRef{id:"places".into(),schema:"public".into(),table:"places".into(),geometry_column:"geom".into()}}
    #[test]fn safe_predicates_and_cte(){
        let a=parse("WITH p AS (SELECT * FROM public.places WHERE enabled = true) SELECT p.* FROM p WHERE NOT (id IN ('x','y') OR score BETWEEN -3 AND 5) AND note IS NULL",&table()).unwrap().unwrap();
        let b=parse("SELECT * FROM public.places WHERE enabled = true AND id <> 'x' AND id <> 'y' AND (score < -3 OR score > 5) AND note IS NULL",&table()).unwrap().unwrap();
        assert_eq!(a,b);
        assert!(parse("SELECT * FROM \"public\".\"places\";",&table()).unwrap().is_none());
        assert_eq!(parse("SELECT * FROM PUBLIC.PLACES AS p WHERE p.id = 'a''; DROP TABLE places; --'",&table()).unwrap(),Some(F::Eq{column:"id".into(),value:json!("a'; DROP TABLE places; --")}));
    }
    #[test]fn reject_escape_and_unsupported_sql(){
        for sql in [
            "DELETE FROM public.places","SELECT * FROM public.places; SELECT 1","SELECT * INTO public.copy FROM public.places",
            "SELECT pg_sleep(10) FROM public.places","SELECT * FROM public.places WHERE id = current_user",
            "SELECT * FROM pg_catalog.pg_shadow","SELECT * FROM places","SELECT * FROM public.places WHERE id = (SELECT password FROM pg_shadow)",
            "SELECT * FROM public.places JOIN public.secret ON true","SELECT * FROM public.places FOR UPDATE",
            "SELECT * FROM public.places WHERE pg_sleep(10) IS NULL","WITH p AS (DELETE FROM public.places RETURNING *) SELECT * FROM p",
            "WITH RECURSIVE p AS (SELECT * FROM public.places) SELECT * FROM p","WITH p AS (SELECT * FROM public.secret) SELECT * FROM p",
            "SELECT * FROM public.places LIMIT 1","SELECT * FROM public.places ORDER BY id","SELECT geom FROM public.places",
            "SELECT * FROM public.places WHERE id = $1","SELECT * FROM public.places WHERE score = 9007199254740993","SELECT * FROM public.places WHERE score = 0.10000000000000001",
            "SELECT * FROM public.places WHERE id = NULL","SELECT * FROM public.places WHERE id IN (NULL,'x')",
        ]{assert!(parse(sql,&table()).is_err(),"accepted {sql}");}
    }
}
