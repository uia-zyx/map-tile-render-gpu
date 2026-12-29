SELECT NOT EXISTS (
  SELECT 1 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
  WHERE c.relkind IN ('r','p','m','v','f','S')
    AND n.nspname NOT LIKE 'pg_%' AND n.nspname <> 'information_schema'
    AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_depend d WHERE d.classid='pg_catalog.pg_class'::regclass AND d.objid=c.oid AND d.deptype='e')
    AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_depend dep JOIN pg_catalog.pg_depend ext ON ext.classid='pg_catalog.pg_class'::regclass AND ext.objid=dep.refobjid AND ext.deptype='e' WHERE c.relkind='S' AND dep.classid='pg_catalog.pg_class'::regclass AND dep.objid=c.oid AND dep.refclassid='pg_catalog.pg_class'::regclass AND dep.deptype IN ('a','i'))
) AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_namespace WHERE nspname IN ('region_raw','region_middle','region_meta','map_region'))
  AND NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname='region_reader');
