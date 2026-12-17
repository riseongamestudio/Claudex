//! Numeric view choices only. Never persist queries, secrets or transient popovers.
use std::{collections::BTreeMap,sync::{Mutex,OnceLock}};
type Choices=BTreeMap<String,usize>;
fn file()->Option<std::path::PathBuf>{
    if crate::preferences::sandbox() && !std::env::args().any(|a|a=="--smoke"){return None}
    Some(crate::relay::base().ok()?.join("rust-preview/view-options.json"))
}
fn store()-> &'static Mutex<Choices>{
    static DATA:OnceLock<Mutex<Choices>>=OnceLock::new();
    DATA.get_or_init(||Mutex::new(file().and_then(|p|std::fs::read(p).ok())
        .and_then(|s|serde_json::from_slice(&s).ok()).unwrap_or_default()))
}
pub fn get(key:&str,default:usize)->usize{
    store().lock().unwrap_or_else(|e|e.into_inner()).get(key).copied().unwrap_or(default)
}
pub fn set(key:&str,value:usize){
    let Some(path)=file() else{return};
    let mut data=store().lock().unwrap_or_else(|e|e.into_inner());
    if data.get(key)==Some(&value){return}
    data.insert(key.into(),value);
    let tmp=path.with_extension("json.tmp");
    if let Err(error)=(||->std::io::Result<()>{
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&tmp,serde_json::to_vec(&*data)?)?;
        std::fs::rename(tmp,path)
    })(){eprintln!("View preferences: {error}");}
}

pub fn extras(kind:usize)->Vec<(usize,crate::history::Chat,bool)>{
    use rusqlite::{Connection,OpenFlags};
    let home=crate::history::home();
    let Ok(root)=home.join("sessions").canonicalize() else{return vec![]};
    let Ok(db)=Connection::open_with_flags(home.join("state_5.sqlite"),OpenFlags::SQLITE_OPEN_READ_ONLY) else{return vec![]};
    let Ok(mut q)=db.prepare("SELECT id,rollout_path,updated_at,CASE WHEN thread_source='subagent' THEN 3 ELSE 2 END,coalesce(nullif(agent_nickname,''),nullif(name,''),substr(title,1,90),'') FROM threads WHERE archived=0 AND (thread_source='subagent' OR source IN ('cli','exec')) ORDER BY updated_at DESC LIMIT 1000") else{return vec![]};
    let Ok(rows)=q.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,usize>(3)?,r.get::<_,String>(4)?))) else{return vec![]};
    let rows=rows.flatten().collect::<Vec<_>>();drop(q);drop(db);
    rows.into_iter().filter_map(|(id,file,updated,k,mut name)|{
        if kind!=0 && k!=kind || uuid::Uuid::parse_str(&id).is_err(){return None}
        let path=std::path::PathBuf::from(file).canonicalize().ok()?;
        if !path.starts_with(&root)||!path.file_name()?.to_str()?.ends_with(&format!("-{id}.jsonl")){return None}
        if name.trim().is_empty() || name.starts_with("/root"){name=format!("{} {}",if k==3{"Agent"}else{"CLI"},&id[..8]);}
        let running=crate::monitor::running(&path,chrono::Utc::now().timestamp()).unwrap_or(false);
        Some((k,crate::history::Chat{id,name,path,updated},running))
    }).collect()
}
