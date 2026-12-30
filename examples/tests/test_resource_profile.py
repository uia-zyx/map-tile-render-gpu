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
            16384:(2048,6144,5,512,2048),32768:(4096,12288,10,512,4096)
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
        self.assertEqual(p["work_mem"],"487kB")
        self.assertEqual(profile(12288,12)["max_connections"],"80")
        self.assertEqual(profile(4096,2,REGION_PG_MAX_CONNECTIONS="800")["work_mem"],"163kB")
        self.assertEqual(profile(32768,16,REGION_PG_MAX_CONNECTIONS="800",REGION_PG_WORK_MEM="3MB")["work_mem"],"3MB")
        self.assertEqual(profile(4096,2)["max_connections"],"50")
        for bad in ["0","801","-1","1.5","x","00080","080"]:
            with self.assertRaises(subprocess.CalledProcessError):
                profile(8192,8,REGION_PG_MAX_CONNECTIONS=bad)

    def test_auto_default_and_explicit_storage_profiles(self):
        auto=profile(12288,12)
        self.assertEqual(auto["storage"],"generic")
        self.assertEqual(auto["storage_basis"],"unknown_generic")
        self.assertEqual(auto["jit"],"off")
        self.assertEqual(auto["autovacuum_analyze_scale_factor"],"0.02")
        nvme=profile(12288,12,REGION_PG_STORAGE="nvme")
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

    def test_storage_classification_reports_only_visible_evidence(self):
        for device,rotational,expected in [
            ("/sys/devices/pci/nvme0/nvme0n1","0","nvme"),
            ("/sys/devices/pci/block/sda","0","ssd"),
            ("/sys/devices/pci/block/sda","1","hdd"),
            ("/sys/devices/pci/block/sda","","generic"),
            ("/sys/devices/virtual/block/dm-0","0","generic"),
            ("/sys/devices/pci/virtio2/block/vda","0","generic"),
        ]:
            out=subprocess.check_output(["sh",str(SCRIPT),"storage",device,rotational],env=ENV,text=True).strip()
            self.assertEqual(out,expected)

    def test_work_memory_models_parallel_and_connection_budget(self):
        for memory in (256,1024,4096,8192,32768):
            for limit in ("20","100","800"):
                p=profile(memory,16,REGION_PG_MAX_CONNECTIONS=limit)
                work=p["work_mem"]
                kib=int(work[:-2])*(1024 if work.endswith("MB") else 1)
                # PostgreSQL minimum of 64kB is the only permitted exception.
                self.assertLessEqual(kib,max(64,int(p["automatic_work_mem_guard_kib"])))
                self.assertEqual(int(p["automatic_work_mem_guard_kib"]),memory*1024//(32*(int(limit)+int(p["max_parallel_workers"]))))
        p=profile(4096,2,REGION_PG_MAX_CONNECTIONS="100",REGION_PG_MAX_PARALLEL_WORKERS="8")
        self.assertLess(int(p["automatic_work_mem_guard_kib"]),int(profile(4096,2,REGION_PG_MAX_CONNECTIONS="100")["automatic_work_mem_guard_kib"]))

    def test_maintenance_and_jit_override_precedence(self):
        p=profile(4096,2)
        self.assertEqual(p["autovacuum_max_workers"],"2")
        self.assertEqual(p["autovacuum_vacuum_scale_factor"],"0.1")
        self.assertEqual(p["track_io_timing"],"off")
        self.assertEqual(profile(32768,16)["autovacuum_max_workers"],"4")
        legacy=profile(8192,8,REGION_PG_PROFILE="legacy")
        self.assertEqual(legacy["jit"],"on")
        self.assertEqual(legacy["autovacuum_analyze_scale_factor"],"0.1")
        overridden=profile(8192,8,REGION_PG_JIT="on",REGION_PG_AUTOVACUUM_MAX_WORKERS="5",
                           REGION_PG_AUTOVACUUM_ANALYZE_SCALE_FACTOR="0.03",REGION_PG_AUTOVACUUM_VACUUM_SCALE_FACTOR="0.15",
                           REGION_PG_TRACK_IO_TIMING="on")
        self.assertEqual((overridden["jit"],overridden["autovacuum_max_workers"],overridden["autovacuum_analyze_scale_factor"],overridden["autovacuum_vacuum_scale_factor"],overridden["track_io_timing"]),("on","5","0.03","0.15","on"))
        for bad in [{"REGION_PG_JIT":"bad"},{"REGION_PG_AUTOVACUUM_MAX_WORKERS":"17"},{"REGION_PG_AUTOVACUUM_ANALYZE_SCALE_FACTOR":"-1"},{"REGION_PG_AUTOVACUUM_VACUUM_SCALE_FACTOR":"1.1"},{"REGION_PG_TRACK_IO_TIMING":"2"}]:
            with self.assertRaises(subprocess.CalledProcessError):
                profile(4096,2,**bad)

    def test_wal_and_background_worker_profile(self):
        small=profile(4096,2)
        self.assertEqual((small["max_wal_size"],small["wal_compression"],small["huge_pages"]),("1024MB","off","try"))
        self.assertEqual((small["checkpoint_timeout"],small["checkpoint_completion_target"],small["autovacuum_naptime"]),("10min","0.9","30s"))
        p=profile(32768,16)
        self.assertEqual((p["wal_compression"],p["max_worker_processes"]),("on","10"))
        self.assertGreaterEqual(int(p["max_worker_processes"]),int(p["max_parallel_workers"]))
        legacy=profile(4096,2,REGION_PG_PROFILE="legacy")
        self.assertEqual((legacy["min_wal_size"],legacy["checkpoint_timeout"],legacy["wal_compression"]),("80MB","5min","off"))
        override=profile(4096,2,REGION_PG_MAX_WAL_SIZE="2GB",REGION_PG_MIN_WAL_SIZE="512MB",
            REGION_PG_WAL_COMPRESSION="pglz",REGION_PG_CHECKPOINT_TIMEOUT="15min",
            REGION_PG_AUTOVACUUM_NAPTIME="1min",REGION_PG_MAX_WORKER_PROCESSES="12",REGION_PG_HUGE_PAGES="off")
        self.assertEqual((override["max_wal_size"],override["min_wal_size"],override["wal_compression"],
                         override["checkpoint_timeout"],override["autovacuum_naptime"],
                         override["max_worker_processes"],override["huge_pages"]),
                         ("2GB","512MB","pglz","15min","1min","12","off"))
        for bad in [{"REGION_PG_HUGE_PAGES":"on"},{"REGION_PG_WAL_COMPRESSION":"invalid"},
                    {"REGION_PG_MAX_PARALLEL_WORKERS":"12","REGION_PG_MAX_WORKER_PROCESSES":"8"}]:
            with self.assertRaises(subprocess.CalledProcessError):
                profile(4096,2,**bad)

    def test_invalid_inputs(self):
        for memory,cpu,env in [(0,2,{}),(128,2,{}),(4096,0,{}),("invalid",2,{}),
                (4096,2,{"REGION_PG_PROFILE":"unknown"}),(4096,2,{"REGION_PG_STORAGE":"bogus"})]:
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
