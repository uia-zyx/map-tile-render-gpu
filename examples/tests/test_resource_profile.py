"""Pure local tests, no PostgreSQL or Docker required."""
import os
from pathlib import Path
import subprocess
import unittest

SCRIPT = Path(__file__).parent.parent/"import/resource-profile.sh"
ENV = {k:v for k,v in os.environ.items() if not k.startswith("REGION_PG_")}


def profile(memory, cpu, **env):
    result = subprocess.run(["sh", str(SCRIPT), "profile", str(memory), str(cpu)],
                            env={**ENV, **env}, text=True, capture_output=True, check=True)
    return dict(line.split("=", 1) for line in result.stdout.splitlines())


class ResourceProfile(unittest.TestCase):
    def test_bounds_and_four_memory_levels(self):
        for mem, expected in {
            4096:(512,1536,1,128,512),8192:(1024,3072,2,256,1024),
            16384:(2048,6144,4,512,2048),32768:(4096,12288,8,512,4096)
        }.items():
            p = profile(mem, 16)
            observed=tuple(int(p[k].removesuffix("MB")) for k in (
                "shared_buffers","effective_cache_size","work_mem","maintenance_work_mem","import_cache_mib"))
            self.assertEqual(observed, expected)
            self.assertEqual(p["max_parallel_workers"],"6" if mem >= 8192 else "2")
            self.assertEqual(p["max_parallel_workers_per_gather"],"2" if mem >= 8192 else "1")
            self.assertEqual(p["import_threads"],"8")
        self.assertEqual(profile(262144,128)["shared_buffers"],"4096MB")
        self.assertEqual(profile(1024,1)["max_parallel_workers"],"0")
        self.assertEqual(profile(1024,1)["import_threads"],"1")

    def test_override_precedence_storage_and_legacy(self):
        p = profile(8192,4,REGION_PG_PROFILE="legacy",REGION_PG_STORAGE="ssd",
                    REGION_PG_SHARED_BUFFERS="192MB",REGION_PG_WORK_MEM="3MB",
                    REGION_PG_EFFECTIVE_CACHE_SIZE="auto",REGION_PG_RANDOM_PAGE_COST="2.5")
        self.assertEqual(p["shared_buffers"],"192MB")
        self.assertEqual(p["work_mem"],"3MB")
        self.assertEqual(p["effective_cache_size"],"1GB")
        self.assertEqual(p["random_page_cost"],"2.5")
        self.assertEqual(p["effective_io_concurrency"],"100")
        self.assertEqual(profile(4096,2,REGION_PG_STORAGE="hdd")["random_page_cost"],"4.0")
        self.assertEqual(profile(4096,2,REGION_PG_STORAGE="ssd")["random_page_cost"],"1.1")

    def test_high_connection_override_does_not_expand_work_mem(self):
        p=profile(12288,12,REGION_PG_MAX_CONNECTIONS="800")
        self.assertEqual(p["max_connections"],"800")
        self.assertEqual(p["work_mem"],"3MB")
        self.assertEqual(profile(12288,12)["max_connections"],"80")
        self.assertEqual(profile(4096,2,REGION_PG_MAX_CONNECTIONS="800")["work_mem"],"1MB")
        self.assertEqual(profile(32768,16,REGION_PG_MAX_CONNECTIONS="800",REGION_PG_WORK_MEM="3MB")["work_mem"],"3MB")
        self.assertEqual(profile(4096,2)["max_connections"],"50")
        for bad in ["0","801","-1","1.5","x","00080","080"]:
            with self.assertRaises(subprocess.CalledProcessError):
                profile(8192,8,REGION_PG_MAX_CONNECTIONS=bad)

    def test_nvme_default_and_explicit_storage_profiles(self):
        nvme=profile(12288,12)
        self.assertEqual(nvme["storage"],"nvme")
        self.assertEqual(nvme["random_page_cost"],"1.1")
        self.assertEqual(nvme["effective_io_concurrency"],"200")
        self.assertEqual(nvme["maintenance_io_concurrency"],"100")
        self.assertEqual(nvme["default_statistics_target"],"250")
        ssd=profile(8192,8,REGION_PG_STORAGE="ssd",REGION_PG_ANALYZE_STATISTICS_TARGET="400")
        self.assertEqual(ssd["effective_io_concurrency"],"100")
        self.assertEqual(ssd["maintenance_io_concurrency"],"64")
        self.assertEqual(ssd["default_statistics_target"],"400")
        generic=profile(4096,2,REGION_PG_STORAGE="generic",REGION_PG_MAINTENANCE_IO_CONCURRENCY="12")
        self.assertEqual(generic["maintenance_io_concurrency"],"12")
        self.assertEqual(generic["effective_io_concurrency"],"16")
        with self.assertRaises(subprocess.CalledProcessError):
            profile(4096,2,REGION_PG_ANALYZE_STATISTICS_TARGET="1001")

    def test_invalid_inputs(self):
        for memory,cpu,env in [(0,2,{}),(128,2,{}),(4096,0,{}),("invalid",2,{}),
                (4096,2,{"REGION_PG_PROFILE":"unknown"}),(4096,2,{"REGION_PG_STORAGE":"auto"})]:
            with self.assertRaises(subprocess.CalledProcessError):
                profile(memory,cpu,**env)

    def test_cgroup_finite_unlimited_and_malformed_limits(self):
        for limit,quota,period,expected in [
            ("4294967296","250000","100000","4096 2"),
            ("max","max","100000","32768 16"),
            ("9223372036854771712","-1","100000","32768 16"),
            ("broken","broken","bad","32768 16"),
            ("0","50000","100000","0 1"),
        ]:
            out=subprocess.check_output(["sh",str(SCRIPT),"limits","32768","16",limit,quota,period],
                                        env=ENV,text=True).strip()
            self.assertEqual(out,expected)

    def test_actual_detection(self):
        raw = subprocess.check_output(["sh",str(SCRIPT),"profile"],env=ENV,text=True)
        p=dict(line.split("=",1) for line in raw.splitlines())
        self.assertGreaterEqual(int(p["effective_memory_mib"]),256)
        self.assertGreaterEqual(int(p["effective_cpu_count"]),1)
        if Path("/sys/fs/cgroup/memory.max").exists():
            limit=Path("/sys/fs/cgroup/memory.max").read_text().strip()
            if limit.isdigit():
                self.assertLessEqual(int(p["effective_memory_mib"]),int(limit)//1048576)
        self.assertLessEqual(int(p["effective_cpu_count"]),len(os.sched_getaffinity(0)) if hasattr(os,"sched_getaffinity") else os.cpu_count())


if __name__ == "__main__":
    unittest.main()
