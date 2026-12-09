// Bounded, fixed QA workload, never used as an arbitrary execution entrypoint.
use std::{fs,io::Write,sync::{Arc,atomic::{AtomicBool,Ordering}},time::{Duration,Instant}};
fn cg(name:&str)->String{fs::read_to_string(format!("/sys/fs/cgroup/{name}")).unwrap()}
fn count(name:&str,key:&str)->u64{
    cg(name).lines().find_map(|line|{
        let mut words=line.split_whitespace();
        if words.next()?==key{words.next()?.parse().ok()}else{None}
    }).unwrap()
}
fn limits(){
    for (name,value) in [("cpu.max","25000 100000"),("memory.max","134217728"),("memory.swap.max","0"),("pids.max","16")]{
        assert_eq!(cg(name).trim(),value);
    }
}
fn main(){
    limits();
    match std::env::args().nth(1).as_deref(){
        Some("enforce")=>{
            assert!(fs::write("/workspace/denied.txt","no").is_err());
            assert!(fs::read("/private.txt").is_err());
            let before=count("cpu.stat","nr_throttled");
            let start=Instant::now();
            // < 1s wall time, 0.25 CPU quota. No unbounded CPU workload.
            let mut n=1u64;
            while start.elapsed()<Duration::from_millis(900){
                for _ in 0..1024 {n=std::hint::black_box(n.wrapping_mul(6364136223846793005).wrapping_add(1));}
            }
            std::hint::black_box(n);
            let throttled=count("cpu.stat","nr_throttled")-before;
            assert!(throttled>0);
            let before=count("pids.events","max");
            let done=Arc::new(AtomicBool::new(false));
            let mut threads=Vec::new();
            let mut denied=0;
            // Only 20 attempts; no recursive spawning.
            for _ in 0..20{
                let done=done.clone();
                match std::thread::Builder::new().stack_size(64*1024).spawn(move||{
                    let deadline=Instant::now()+Duration::from_secs(2);
                    while !done.load(Ordering::Acquire)&&Instant::now()<deadline{std::thread::sleep(Duration::from_millis(10));}
                }){
                    Ok(t)=>threads.push(t),Err(_)=>denied+=1,
                }
            }
            let pids=cg("pids.current").trim().parse::<u64>().unwrap();
            assert!(pids<=16&&denied>0&&count("pids.events","max")>before);
            done.store(true,Ordering::Release);
            for t in threads{t.join().unwrap();}
            let mut file=fs::File::create("/tmp/bounded.bin").unwrap();
            let chunk=vec![42u8;1024*1024];
            let mut written=0usize;
            let mut full=false;
            for _ in 0..17 {
                match file.write_all(&chunk){Ok(())=>written+=chunk.len(),Err(e)=>{
                    assert_eq!(e.raw_os_error(),Some(28));full=true;break;
                }}
            }
            assert!(full&&written<=16*1024*1024);
            drop(file);
            fs::remove_file("/tmp/bounded.bin").unwrap();
            println!("PASS cpu_throttled={throttled} pids={pids} denied_threads={denied} scratch_bytes={written}");
        },
        Some("memory")=>{
            use std::os::unix::process::ExitStatusExt;
            let before=count("memory.events","oom_kill");
            let status=std::process::Command::new("/probe").arg("memory-child").status().unwrap();
            let killed=count("memory.events","oom_kill")-before;
            assert_eq!(status.signal(),Some(9));
            assert!(killed>0);
            println!("PASS memory_oom_kills={killed}");
        },
        Some("memory-child")=>{
            // This allocation is bounded to 144 MiB, above the verified 128 MiB
            // cgroup ceiling. Touch every page; no swap and no host allocation loop.
            let mut data=vec![0u8;144*1024*1024];
            for page in data.chunks_mut(4096){page[0]=std::hint::black_box(42);}
            std::hint::black_box(&data);
            panic!("memory ceiling was not enforced");
        },
        Some("flood")=>{
            let mut out=std::io::stdout().lock();
            let chunk=[b'x';4096];
            for _ in 0..300 { if out.write_all(&chunk).is_err(){return;} }
        },
        Some("hold")=>{
            std::thread::sleep(Duration::from_secs(6));
            println!("PASS sibling finished");
        },
        Some("deadline")=>std::thread::sleep(Duration::from_secs(8)),
        _=>panic!("unknown fixed probe mode"),
    }
}
