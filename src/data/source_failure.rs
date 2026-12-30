//! Explicitly recoverable source failures. Do not construct these from raw
//! driver strings, unknown errors, bad request input or security failures.
//! No database names, SQL, connection strings or file paths are retained.
use serde::Serialize;
use std::fmt;

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize)]
#[serde(rename_all="snake_case")]
pub enum SourceFailureKind {
    ConnectionUnavailable,
    QueryTimeout,
    MissingRelation,
    InvalidFilter,
    FeatureBudget,
    TegolaSourceInvalid,
    TegolaCoverage,
    TegolaStyle,
    TegolaPermissionDenied,
    RasterUnavailable,
    RasterEmpty,
    RasterTimeout,
    RasterBandsUnavailable,
}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub struct SourceFailure(pub SourceFailureKind);
impl fmt::Display for SourceFailure {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {
        f.write_str(match self.0 {
            SourceFailureKind::ConnectionUnavailable=>"configured source connection unavailable",
            SourceFailureKind::QueryTimeout=>"configured source query timed out",
            SourceFailureKind::MissingRelation=>"configured source relation or geometry column missing",
            SourceFailureKind::InvalidFilter=>"saved source filter no longer matches source columns",
            SourceFailureKind::FeatureBudget=>"configured source exceeds feature or byte budget; zoom in",
            SourceFailureKind::TegolaSourceInvalid=>"Tegola source group failed strict geometry or cache validation",
            SourceFailureKind::TegolaCoverage=>"Tegola source coverage is insufficient for this layer style",
            SourceFailureKind::TegolaStyle=>"Tegola layer style or source fields require recompilation",
            SourceFailureKind::TegolaPermissionDenied=>"Configured Tegola relation is not accessible to the read-only role",
            SourceFailureKind::RasterUnavailable=>"configured raster source file unavailable",
            SourceFailureKind::RasterEmpty=>"configured raster source file is empty",
            SourceFailureKind::RasterTimeout=>"configured raster source processing timed out",
            SourceFailureKind::RasterBandsUnavailable=>"selected raster data bands are unavailable",
        })
    }
}
impl std::error::Error for SourceFailure {}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum DriverPhase {Connect,Metadata,Query}
/// Only exact known SQLSTATEs are recoverable. Authentication, permission,
/// projection/geometry errors, generated-SQL syntax bugs and unknown states
/// are fatal. Never pattern-match the text returned by a database server.
fn classify_sqlstate(code:&str,phase:DriverPhase)->Option<SourceFailureKind>{
    use SourceFailureKind::*;
    match code {
        "08000"|"08001"|"08003"|"08006"|"08007"|"57P01"|"57P02"|"57P03"|"53300"=>Some(ConnectionUnavailable),
        "3D000" if phase==DriverPhase::Connect=>Some(ConnectionUnavailable),
        "57014"|"55P03" if phase!=DriverPhase::Connect=>Some(QueryTimeout),
        "42P01"|"42703"|"3F000" if phase!=DriverPhase::Connect=>Some(MissingRelation),
        _=>None,
    }
}
/// SQLSTATE/IO classification is deliberately conservative; an opaque DSN
/// parse/TLS/protocol/auth error is not silently converted to a partial tile.
pub fn classify_driver(error:&tokio_postgres::Error,phase:DriverPhase)->Option<SourceFailureKind>{
    if let Some(db)=error.as_db_error(){return classify_sqlstate(db.code().code(),phase);}
    if error.is_closed(){return Some(SourceFailureKind::ConnectionUnavailable);}
    let mut source=std::error::Error::source(error);
    while let Some(cause)=source{
        if let Some(io)=cause.downcast_ref::<std::io::Error>(){
            use std::io::ErrorKind::*;
            return match io.kind(){ConnectionRefused|ConnectionAborted|ConnectionReset|NotConnected|BrokenPipe|UnexpectedEof|AddrNotAvailable|HostUnreachable|NetworkUnreachable=>Some(SourceFailureKind::ConnectionUnavailable),TimedOut=>Some(if phase==DriverPhase::Connect{SourceFailureKind::ConnectionUnavailable}else{SourceFailureKind::QueryTimeout}),_=>None};
        }
        source=cause.source();
    }
    None
}
/// Return a sanitized error regardless of whether it is recoverable. The
/// fallback is a fixed caller-owned message, never raw driver diagnostics.
pub fn driver_failure(error:tokio_postgres::Error,phase:DriverPhase,fallback:&'static str)->anyhow::Error{
    classify_driver(&error,phase).map_or_else(||anyhow::anyhow!(fallback),|kind|SourceFailure(kind).into())
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn driver_classification_is_exact_and_fail_closed(){
        assert_eq!(classify_sqlstate("42P01",DriverPhase::Query),Some(SourceFailureKind::MissingRelation));
        assert_eq!(classify_sqlstate("42703",DriverPhase::Metadata),Some(SourceFailureKind::MissingRelation));
        assert_eq!(classify_sqlstate("57014",DriverPhase::Query),Some(SourceFailureKind::QueryTimeout));
        assert_eq!(classify_sqlstate("08006",DriverPhase::Connect),Some(SourceFailureKind::ConnectionUnavailable));
        for code in ["42501","28P01","28000","42601","22023","XX000","08P01","unexpected"]{
            for phase in [DriverPhase::Connect,DriverPhase::Metadata,DriverPhase::Query]{assert_eq!(classify_sqlstate(code,phase),None);}
        }
    }
}
