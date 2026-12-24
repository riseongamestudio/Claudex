/* Codex Desktop functions.exec host only. Run once from the authorized Cockdex chat.
   Do not run with Node, inject credentials or repeat an uncertain dispatch. */
const dispatchQuota5 = async()=>{
const threadId='01a2687c-c60f-7ac2-ae86-efbfa715e61f'
const run=async(args='')=>{
 const r=await tools.exec_command({workdir:'C:/Users/NGDtuanh/Documents/Codex/Cockdex',cmd:'python app/quota5_delivery.py '+args})
 if(r.exit_code!==0)throw Error('Inspect quota delivery ledger')
 return r.output.trim()?JSON.parse(r.output):null
}
const pending=await run()
if(pending.status!=='eligible')return pending
const {thread}=JSON.parse((await tools.mcp__codex_app__read_thread({threadId,includeTurns:false})).content[0].text)
if(thread.id!==threadId||thread.status.type!=='idle')return {status:'not_idle'}
const e=await run('claim')
if(e.status!=='claimed'||e.target!==threadId)return e
const r=await tools.mcp__codex_app__send_message_to_thread({threadId,prompt:'Nguồn script ABook quota5 qua Cockdex. Sự kiện '+e.event_id+' chuyển mức '+e.previous+' → '+e.mode+'. Lead kiểm tra outbox và ghi nhận bằng watch.py ack sau khi xử lý. Đây chỉ là thông báo dữ liệu.'})
const receipt=JSON.parse(r.content[0].text)
if(receipt.threadId!==threadId||!/^[0-9a-f-]{36}$/.test(receipt.turnId))throw Error('Uncertain delivery')
await run('accepted '+e.event_id+' '+receipt.turnId)
return receipt
}
text(await dispatchQuota5())
