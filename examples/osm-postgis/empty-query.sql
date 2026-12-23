SELECT NOT EXISTS (
  SELECT 1
  FROM pg_catalog.pg_class c
  JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
  WHERE c.relkind IN ('r','p','m','v','f','S')
    AND n.nspname NOT LIKE 'pg_%'
    AND n.nspname <> 'information_schema'
    AND NOT EXISTS (
      SELECT 1 FROM pg_catalog.pg_depend d
      WHERE d.classid='pg_catalog.pg_class'::regclass
        AND d.objid=c.oid AND d.deptype='e'
    )
    AND NOT EXISTS (
      SELECT 1 FROM pg_catalog.pg_depend dep_owner
      JOIN pg_catalog.pg_depend ext ON ext.classid='pg_catalog.pg_class'::regclass
        AND ext.objid=dep_owner.refobjid AND ext.deptype='e'
      WHERE c.relkind='S' AND dep_owner.classid='pg_catalog.pg_class'::regclass
        AND dep_owner.objid=c.oid AND dep_owner.refclassid='pg_catalog.pg_class'::regclass
        AND dep_owner.deptype IN ('a','i')
    )
) AND to_regnamespace('osm_demo') IS NULL AS empty_database
