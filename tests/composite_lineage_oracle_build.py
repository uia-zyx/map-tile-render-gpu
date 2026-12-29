#!/usr/bin/env python3
"""CI-only diagnostic binary: compare old and new exact live lineage stamps."""
import pathlib,sys
old,new=map(pathlib.Path,sys.argv[1:3])
old=old.read_text();new_text=new.read_text()
begin=old.index('fn final_source_stamp(')
end=old.index('\n/// Encode a deadline',begin)
legacy=old[begin:end].replace('fn final_source_stamp(','fn legacy_source_stamp(',1)
wrapper='''fn final_source_stamp(s:&Shared,tile:Tile,layers:&[usize])->Result<FinalLineage,&'static str>{
    let a=legacy_source_stamp(s,tile,layers);
    let b=optimized_source_stamp(s,tile,layers);
    assert_eq!(a,b,"native final source lineage differs from previous implementation");
    tracing::debug!(target:observability::TARGET,request_id=observability::request_id(),"lineage_exact_stamp_oracle");
    b
}
'''
assert new_text.count('fn final_source_stamp(')==1
new_text=new_text.replace('fn final_source_stamp(','fn optimized_source_stamp(',1)
idx=new_text.index('\n/// Encode a deadline')
new.write_text(new_text[:idx]+'\n'+legacy+'\n'+wrapper+new_text[idx:])
