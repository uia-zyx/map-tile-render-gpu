import os,resource,subprocess,sys,time
out,*cmd=sys.argv[1:]
t=time.perf_counter()
p=subprocess.run(cmd)
with open(out,'w') as f:f.write(f"sec={time.perf_counter()-t:.4f} rss_kib={resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss}\n")
sys.exit(p.returncode)
