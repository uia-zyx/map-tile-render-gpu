"""Focused fixture routing/idempotence guard, no local DB/HTTP needed."""
import unittest
from regional_export_scope import FULL_REGION_PROJECT, TULA_PROBE, regional_export_scope

class ScopeTest(unittest.TestCase):
    def test_synthetic_fixture_preserves_root_and_does_not_open_database(self):
        def forbidden(*args, **kwargs):
            raise AssertionError("non-regional fixture touched the managed gate")
        self.assertEqual(regional_export_scope("http://127.0.0.1:8082/", "monaco", forbidden),
                         ("http://127.0.0.1:8082", None))

    def test_tula_reuses_exact_full_region_project(self):
        # Exercise the production fixture helper's actual clone_configured()
        # decision with a preceding project already present.
        from pathlib import Path
        import sys
        sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"examples"/"tests"))
        from tegola_regional_gate import RegionalGate

        calls=[]
        class ExistingGate(RegionalGate):
            def obj(self,path,body=None,method=None):
                calls.append((path,body,method))
                assert path=="/api/projects" and body is None and method is None
                return {"projects":[{"id":FULL_REGION_PROJECT}]}
            def ensure(self,prefix,allow_empty=False,probe=None):
                calls.append(("ensure",prefix,probe))
                assert probe==TULA_PROBE
                return {"available":True}

        first, gate = regional_export_scope("http://127.0.0.1:8082", "tula", ExistingGate)
        second, _ = regional_export_scope("http://127.0.0.1:8082/", "tula", ExistingGate)
        expected = "http://127.0.0.1:8082/api/projects/ci-tegola-full-region"
        self.assertEqual(first,expected)
        self.assertEqual(second,expected)
        self.assertIsInstance(gate,ExistingGate)
        self.assertEqual(calls, [
            ("/api/projects",None,None),
            ("ensure","/api/projects/ci-tegola-full-region",TULA_PROBE),
            ("/api/projects",None,None),
            ("ensure","/api/projects/ci-tegola-full-region",TULA_PROBE),
        ])
        self.assertEqual(first+"/exports/sheets",expected+"/exports/sheets")
        self.assertEqual(first+"/wms?x=1",expected+"/wms?x=1")

    def test_project_absent_creates_exact_unmodified_clone_and_verifies(self):
        from pathlib import Path
        import sys
        sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"examples"/"tests"))
        from tegola_regional_gate import RegionalGate
        calls=[]
        class MissingGate(RegionalGate):
            def obj(self,path,body=None,method=None):
                calls.append((path,body,method))
                return {"projects":[]} if path=="/api/projects" else {"applied":True}
            def ensure(self,prefix,allow_empty=False,probe=None):
                calls.append(("ensure",prefix,probe))
                return {"available":True}
        url,gate=regional_export_scope("http://127.0.0.1:8082","tula",MissingGate)
        prefix="/api/projects/ci-tegola-full-region"
        self.assertEqual(url,"http://127.0.0.1:8082"+prefix)
        self.assertEqual(calls,[
            ("/api/projects",None,None),
            (prefix,{"title":"Unmodified configured regional CI style","clone_configured":True},"POST"),
            ("ensure",prefix,TULA_PROBE),
        ])
if __name__=="__main__":unittest.main()
