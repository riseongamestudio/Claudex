/* Monitor control keeps its own DOM; polling never replaces an active form or feed. */
(()=>{'use strict';
 // A receipt digest compares complete input even when its display preview is
 // shortened. TextEncoder exists on HTTP Android; SubtleCrypto does not.
 function inputDigest(value){
  const bytes=typeof TextEncoder!=='undefined'?new TextEncoder().encode(value):Uint8Array.from(unescape(encodeURIComponent(value)),c=>c.charCodeAt(0));
  const length=Math.ceil((bytes.length+9)/64)*64,data=new Uint8Array(length);data.set(bytes);data[bytes.length]=128;
  const view=new DataView(data.buffer);view.setUint32(length-4,bytes.length*8);view.setUint32(length-8,Math.floor(bytes.length/0x20000000));
  const h=[0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19],k=[0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2];
  const rotate=(v,n)=>(v>>>n)|(v<<(32-n)),w=new Uint32Array(64);
  for(let offset=0;offset<length;offset+=64){
   for(let i=0;i<16;i++)w[i]=view.getUint32(offset+i*4);
   for(let i=16;i<64;i++){const a=w[i-15],b=w[i-2];w[i]=(w[i-16]+(rotate(a,7)^rotate(a,18)^(a>>>3))+w[i-7]+(rotate(b,17)^rotate(b,19)^(b>>>10)))>>>0;}
   let [a,b,c,d,e,f,g,t]=h;
   for(let i=0;i<64;i++){const s=(t+(rotate(e,6)^rotate(e,11)^rotate(e,25))+((e&f)^(~e&g))+k[i]+w[i])>>>0,z=((rotate(a,2)^rotate(a,13)^rotate(a,22))+((a&b)^(a&c)^(b&c)))>>>0;t=g;g=f;f=e;e=(d+s)>>>0;d=c;c=b;b=a;a=(s+z)>>>0;}
   [a,b,c,d,e,f,g,t].forEach((v,i)=>h[i]=(h[i]+v)>>>0);
  }
  return h.map(v=>v.toString(16).padStart(8,'0')).join('');
 }
 const el=(tag,text,cls)=>{const n=document.createElement(tag);if(text!==undefined)n.textContent=text;if(cls)n.className=cls;return n;};
 const button=(text,fn,cls)=>{const b=el('button',text,cls);b.type='button';b.onclick=fn;return b;};
 const statusLabels={running:'Đang chạy',idle:'Chờ tin nhắn',disconnected:'Mất kết nối',failed:'Lượt chạy gặp lỗi',blocked:'Lượt chạy bị chặn',cancelled:'Lượt chạy đã huỷ'};
 let csrf='',local=false,authenticated=false,sessionGeneration=0,opened=false,selected='',snapshot={threads:[],pending:[]},version=-1,timer,busy=false,queued=false,previousFocus,mode='',requestTarget='',clientError='',embeddedHost=null,presentation='modal',modalIntent='',initializing=null,initializePresentation=false,pollEpoch=0,statePollController=null;
 const pendingSends=new Map(),uncertainRequests=new Set(),outboxes=new Map(),observedMessages=new Map();let nativeCommandPending=false;
 const observedThreadStates=new Map(),pendingInterrupts=new Map(),parentStopRequests=new Map();let searchContext=null;
 const externalRoutes=new Map(),externalDiscovering=new Set();let externalSelectionEpoch=0;
 let pairTimer,pairEpoch=0,createHistory=false,pairCount=-1,pairTarget='',lastPairRequest='';
 function invalidate(){version=-1;pollEpoch++;queued=true;}
 const setText=(n,value)=>{value=String(value??'');if(n.textContent!==value)n.textContent=value;};
 const setDisabled=(n,value)=>{if(n.disabled!==value)n.disabled=value;};
 const setHidden=(n,value)=>{if(n.hidden!==value)n.hidden=value;};
 const uncertain=e=>e.name==='AbortError'||!e.status||e.status>=500;
 const drafts=new Map(),messageNodes=new Map(),requestNodes=new Map(),threadNodes=new Map();
 const launch=button('Điều khiển',()=>open(),'control-open'),count=el('span','','control-count');launch.append(count);
 if(!document.getElementById('controlled-detail'))document.querySelector('.topbar')?.append(launch);
 const overlay=el('div',undefined,'control-overlay');overlay.hidden=true;
 const dialog=el('section',undefined,'control-dialog');dialog.setAttribute('role','dialog');dialog.setAttribute('aria-modal','true');dialog.setAttribute('aria-label','Điều khiển Codex');dialog.tabIndex=-1;
 const bar=el('div',undefined,'control-bar'),heading=el('h2','Điều khiển Codex');
 const createButton=button('Chat mới',()=>showCreate()),pairButton=button('Ghép điện thoại',()=>showPair()),closeButton=button('Đóng',()=>close());bar.append(heading,createButton,pairButton,closeButton);
 const body=el('div',undefined,'control-body'),sidebar=el('nav',undefined,'control-sidebar'),main=el('div',undefined,'control-main');sidebar.setAttribute('aria-label','Chat được điều khiển');body.append(sidebar,main);dialog.append(bar,body);overlay.append(dialog);document.body.append(overlay);
 const timeline=el('div',undefined,'control-timeline'),stateLine=el('div','','control-state'),composer=el('form',undefined,'control-composer'),input=el('textarea'),send=el('button','Gửi','control-primary'),stop=button('Dừng',stopTurn),attach=button('Ảnh',()=>chooseAttachment(fileInput),'control-attach'),fileInput=el('input'),attachmentPreview=el('div',undefined,'control-attachment-preview'),activity=el('div',undefined,'control-activity'),activityText=el('span'),activityDetails=el('details',undefined,'control-activity-details'),activityReason=el('p'),activityExtra=el('pre');activityDetails.append(el('summary','Chi tiết'),activityReason,activityExtra);activityDetails.hidden=true;activity.setAttribute('role','status');activity.setAttribute('aria-live','polite');activity.append(el('i',undefined,'control-activity-dot'),activityText,activityDetails);
 let selectedImages=[];const imageDrafts=new Map(),preparingImages=new Map();
 const MESSAGE_BODY_BYTES=8*1024*1024,UPLOAD_BODY_BYTES=28*1024*1024,DRAFT_IMAGE_BYTES=MESSAGE_BODY_BYTES-64*1024; // Reserve room for text and native message wrappers.
 let imagePickerThread=null,filePickerThread=null,nativePaste=null;
 let selectedFiles=[];const fileDrafts=new Map(),uploading=new Map(),uploadInput=el('input'),fileAttach=button('Tệp',()=>chooseAttachment(uploadInput),'control-file-attach');
 const pickerVersion=(navigator.userAgent.match(/(?:Cockdex|CodexCockpit)Android\/(\d+)\.(\d+)\.(\d+)(?=\s|$)/)||[]).slice(1).map(Number);
 const legacyNativePicker=pickerVersion.length===3&&pickerVersion[0]===0&&pickerVersion[1]===1&&pickerVersion[2]<19&&!/\bCockdexAttachments\/1\b/.test(navigator.userAgent);
 const pickerNotice=el('div',undefined,'control-state control-attachment-update');pickerNotice.hidden=true;pickerNotice.setAttribute('role','status');
 const parentRouteNote=el('div',undefined,'control-agent-parent-route');parentRouteNote.hidden=true;
 const openUpdate=()=>window.dispatchEvent(new CustomEvent('cockdex-update-required'));
 pickerNotice.append(el('span','Cần cập nhật ứng dụng Android để chọn ảnh/tệp. '),button('Cập nhật',openUpdate));
 function chooseAttachment(target){if(!legacyNativePicker){if(target===fileInput)imagePickerThread=selected;else filePickerThread=selected;target.click();return;}pickerNotice.hidden=false;openUpdate();}
 const quoteDrafts=new Map(),quotePreview=el('div',undefined,'control-quote-preview');quotePreview.hidden=true;
 function quoteSelection(value){if(typeof value!=='string'||!value.trim()||input.disabled)return;quoteDrafts.set(selected,value.trim().slice(0,8000));renderQuote();input.focus();}
 function renderQuote(){quotePreview.replaceChildren();const quote=quoteDrafts.get(selected);quotePreview.hidden=!quote;if(quote){quotePreview.append(el('blockquote',quote));const remove=button('×',()=>{quoteDrafts.delete(selected);renderQuote();},'control-quote-remove');remove.setAttribute('aria-label','Bỏ đoạn trích dẫn');quotePreview.append(remove);}renderPrimaryAction();}
 uploadInput.type='file';uploadInput.multiple=true;uploadInput.hidden=true;uploadInput.setAttribute('aria-label','Chọn tệp đính kèm');fileAttach.setAttribute('aria-label','Đính kèm tệp');fileAttach.title='Đính kèm tệp';fileAttach.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="m8 12 7-7a4 4 0 0 1 6 6L10 22a6 6 0 0 1-8-8L13 3m-8 14 11-11"/></svg>';
 attach.setAttribute('aria-label','Đính kèm ảnh');attach.title='Đính kèm ảnh';attach.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="3"/><circle cx="8" cy="8" r="1.5"/><path d="m4 18 6-6 4 4 3-3 4 5"/></svg>';stop.classList.add('control-stop');attachmentPreview.hidden=true;
 // Keep the IME/composer stationary until the chooser handles the click.
 // Moving focus on pointerdown can hide the keyboard before pointerup, making
 // an otherwise valid attachment tap miss its original button.
 for(const pickerButton of [attach,fileAttach,send])pickerButton.addEventListener('pointerdown',event=>{if(!pickerButton.disabled&&event.isPrimary!==false&&event.button===0)event.preventDefault();});
 // A WebView can move the entire composer between touchend and its compatibility click.
 const draftControl=target=>target.closest?.('button.control-attachment-open,button.control-attachment-remove,button.cc-context-ring,button.cc-goal-button,button.cc-picker-button');
 let draftTap=null;
 function retainDraftFocus(event){
  if(document.activeElement===input&&event.button===0&&event.isPrimary!==false&&draftControl(event.target))event.preventDefault();
 }
 for(const type of ['pointerdown','mousedown'])composer.addEventListener(type,retainDraftFocus,true);
 composer.addEventListener('touchstart',event=>{
  draftTap=null;
  const button=draftControl(event.target);
  if(!button||button.disabled||document.activeElement!==input||event.touches.length!==1)return;
  const {identifier,clientX,clientY}=event.touches[0];
  draftTap={button,identifier,clientX,clientY,thread:selected};
 },{capture:true,passive:true});
 function sameTap(point){
  return draftTap&&point&&point.identifier===draftTap.identifier&&Math.hypot(point.clientX-draftTap.clientX,point.clientY-draftTap.clientY)<=10;
 }
 composer.addEventListener('touchmove',event=>{
  if(event.touches.length!==1||!sameTap(event.touches[0]))draftTap=null;
 },{capture:true,passive:true});
 composer.addEventListener('touchcancel',()=>{draftTap=null;},true);
 composer.addEventListener('touchend',event=>{
  const tap=draftTap,valid=sameTap(event.changedTouches[0]);
  draftTap=null;
  if(!valid||event.touches.length||!event.cancelable||event.defaultPrevented)return;
  event.preventDefault();
  if(tap.thread===selected&&tap.button.isConnected&&!tap.button.disabled&&draftControl(event.target)===tap.button)tap.button.click();
 },{capture:true,passive:false});
 fileInput.type='file';fileInput.accept='image/png,image/jpeg,image/webp,image/gif';fileInput.multiple=true;fileInput.hidden=true;fileInput.setAttribute('aria-label','Chọn ảnh đính kèm');
 input.placeholder='Nhắn cho Codex…';input.setAttribute('aria-label','Tin nhắn gửi Codex');input.rows=1;send.type='submit';send.setAttribute('aria-label','Gửi tin nhắn');send.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 19V5m-6 6 6-6 6 6"/></svg>';stop.setAttribute('aria-label','Dừng lượt');stop.innerHTML='<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="6" width="12" height="12" rx="2"/></svg>';composer.append(fileInput,uploadInput,attachmentPreview,input,attach,fileAttach,send);
 function imageData(file){
  return new Promise((resolve,reject)=>{const reader=new FileReader();reader.onerror=()=>reject(new Error('Không đọc được ảnh'));reader.onload=()=>{const source=String(reader.result||'');const image=new Image();image.onerror=()=>reject(new Error('Ảnh không hợp lệ'));image.onload=()=>{const max=1600,scale=Math.min(1,max/Math.max(image.naturalWidth||1,image.naturalHeight||1)),canvas=document.createElement('canvas');canvas.width=Math.max(1,Math.round((image.naturalWidth||1)*scale));canvas.height=Math.max(1,Math.round((image.naturalHeight||1)*scale));const ctx=canvas.getContext('2d');ctx.drawImage(image,0,0,canvas.width,canvas.height);resolve(canvas.toDataURL('image/jpeg',.82));};image.src=source;};reader.readAsDataURL(file);});
 }
 function renderAttachmentPreview(){attachmentPreview.replaceChildren();for(const[index,image]of selectedImages.entries()){const wrap=el('span',undefined,'control-attachment'),description='Ảnh đính kèm '+(index+1);const thumb=el('img');thumb.src=image;thumb.alt=description;const preview=button('',event=>{event.stopPropagation();if(typeof window.openChatImage==='function')window.openChatImage(image,description);else{clientError='Chưa mở được ảnh. Tải lại hội thoại rồi thử lại.';renderState();}},'control-attachment-open');preview.setAttribute('aria-label','Xem '+description.toLocaleLowerCase('vi'));preview.title='Xem ảnh';preview.addEventListener('pointerdown',event=>{if(event.isPrimary!==false&&event.button===0)event.preventDefault();});preview.append(thumb);const remove=button('×',event=>{event.stopPropagation();selectedImages=selectedImages.filter(item=>item!==image);imageDrafts.set(selected,selectedImages);renderAttachmentPreview();},'control-attachment-remove');remove.setAttribute('aria-label','Bỏ ảnh');wrap.append(preview,remove);attachmentPreview.append(wrap);}for(const file of selectedFiles){const wrap=el('span',undefined,'control-attachment control-file-preview');wrap.append(el('span',file.name));if(file.state==='uploading'){const progress=el('span','Đang tải…','control-file-status');progress.setAttribute('role','status');wrap.append(progress);}if(file.error)wrap.append(el('span',file.error,'control-error'));const remove=button('×',()=>{selectedFiles=selectedFiles.filter(item=>item!==file);fileDrafts.set(selected,selectedFiles);renderAttachmentPreview();},'control-attachment-remove');remove.setAttribute('aria-label','Bỏ tệp '+file.name);wrap.append(remove);attachmentPreview.append(wrap);}attachmentPreview.hidden=!selectedImages.length&&!selectedFiles.length;renderPrimaryAction();}
 function readFile(file){return new Promise((resolve,reject)=>{const reader=new FileReader();reader.onerror=()=>reject(new Error('Không đọc được tệp'));reader.onload=()=>resolve(String(reader.result).split(',')[1]||'');reader.readAsDataURL(file);});}
 function fileBusy(target,delta){const count=(uploading.get(target)||0)+delta;if(count>0)uploading.set(target,count);else uploading.delete(target);renderState();}
 async function uploadFiles(files,target=selected){fileBusy(target,1);try{for(const file of files){const list=fileDrafts.get(target)||[];const pending={name:file.name,state:'uploading'};list.push(pending);fileDrafts.set(target,list);if(selected===target){selectedFiles=list;renderAttachmentPreview();}try{if(file.size>20*1024*1024)throw new Error('Tối đa 20 MiB/tệp');const result=await request('upload',{thread_id:target,name:file.name,data:await readFile(file)});Object.assign(pending,result,{state:'ready'});}catch(error){pending.state='failed';pending.error=error.message;}if(selected===target)renderAttachmentPreview();}}finally{fileBusy(target,-1);}}

 uploadInput.onchange=async()=>{const files=[...uploadInput.files||[]],target=filePickerThread??selected;filePickerThread=null;uploadInput.value='';if(target!==selected)return;await uploadFiles(files,target);};
 function imageBusy(target,delta){const count=(preparingImages.get(target)||0)+delta;if(count>0)preparingImages.set(target,count);else preparingImages.delete(target);renderState();}
 async function addImages(files,target=selected){imageBusy(target,1);try{const added=[];let bytes=(imageDrafts.get(target)||[]).reduce((sum,image)=>sum+image.length,0);for(const file of files){if(!file.type.startsWith('image/')||file.size>20*1024*1024)throw new Error('Chọn ảnh nhỏ hơn 20 MiB');const image=await imageData(file);if(image.length>1400000)throw new Error('Ảnh quá lớn sau khi thu nhỏ');bytes+=image.length;if(bytes>DRAFT_IMAGE_BYTES)throw new Error('Tổng dung lượng ảnh vượt phần dành cho ảnh của khung truyền 8 MiB');added.push(image);}const next=[...(imageDrafts.get(target)||[]),...added];if(next.reduce((sum,image)=>sum+image.length,0)>DRAFT_IMAGE_BYTES)throw new Error('Tổng dung lượng ảnh vượt phần dành cho ảnh của khung truyền 8 MiB');imageDrafts.set(target,next);if(selected===target){clientError='';selectedImages=next;renderAttachmentPreview();}}catch(error){if(selected===target)clientError='Chưa thêm đợt ảnh mới: '+error.message+'. Các ảnh đã đính kèm vẫn được giữ.';}finally{imageBusy(target,-1);}}

 fileInput.onchange=async()=>{const files=[...fileInput.files||[]],target=imagePickerThread??selected;imagePickerThread=null;fileInput.value='';if(target!==selected)return;await addImages(files,target);};
 // Native paste is a bounded transfer after an explicit OS paste/IME gesture.
 // This receiver never reads the clipboard or a URI itself.
 const pasteTypes=new Set(['image/png','image/jpeg','image/webp','image/gif']);
 const pasteUUID=/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
 function pasteComposerReady(){return authenticated&&opened&&mode==='chat'&&!!selected&&!input.disabled&&document.activeElement===input&&!document.hidden;}
 function cancelNativePaste(nonce){if(!nativePaste||nonce&&nonce!==nativePaste.nonce)return false;const old=nativePaste;nativePaste=null;clearTimeout(old.timer);imageBusy(old.target,-1);return true;}
 function currentNativePaste(nonce){if(!nativePaste||nativePaste.nonce!==nonce)return null;if(Date.now()>nativePaste.expires||selected!==nativePaste.target||location.origin!==nativePaste.origin||!pasteComposerReady()){cancelNativePaste(nonce);return null;}return nativePaste;}
 const nativeAttachments={
  preparePaste(nonce){if(typeof nonce!=='string'||!pasteUUID.test(nonce)||nativePaste||!pasteComposerReady()||attach.disabled)return false;const op={nonce,target:selected,origin:location.origin,expires:Date.now()+15000,files:null,index:0};nativePaste=op;op.timer=setTimeout(()=>cancelNativePaste(nonce),15000);imageBusy(op.target,1);return true;},
  beginPaste(nonce,rows){const op=currentNativePaste(nonce);if(!op||op.files)return false;const valid=Array.isArray(rows)&&rows.length>0&&rows.every(row=>row&&typeof row.name==='string'&&row.name.length>0&&row.name.length<=240&&!/[\\/\x00-\x1f\x7f]/.test(row.name)&&pasteTypes.has(row.type)&&Number.isSafeInteger(row.size)&&row.size>0&&row.size<=20*1024*1024)&&rows.reduce((sum,row)=>sum+row.size,0)<=20*1024*1024;if(!valid){cancelNativePaste(nonce);return false;}op.files=rows.map(row=>({...row,chunks:[],received:0}));return true;},
  appendPaste(nonce,index,base64){const op=currentNativePaste(nonce);if(!op)return false;const row=op.files?.[index];if(!row||index!==op.index||typeof base64!=='string'||!base64.length||base64.length>65536||base64.length%4||!/^[A-Za-z0-9+/]*={0,2}$/.test(base64)){cancelNativePaste(nonce);return false;}try{const decoded=atob(base64);if(decoded.length>49152||row.received+decoded.length>row.size)throw new Error('size');row.chunks.push(Uint8Array.from(decoded,c=>c.charCodeAt(0)));row.received+=decoded.length;if(row.received===row.size)op.index++;return true;}catch{cancelNativePaste(nonce);return false;}},
  finishPaste(nonce){const op=currentNativePaste(nonce);if(!op)return false;if(!op.files||op.index!==op.files.length){cancelNativePaste(nonce);return false;}const files=op.files.map(row=>new File(row.chunks,row.name,{type:row.type}));nativePaste=null;clearTimeout(op.timer);const preparation=addImages(files,op.target);imageBusy(op.target,-1);void preparation;return true;},
  cancelPaste(nonce){return typeof nonce==='string'&&pasteUUID.test(nonce)&&cancelNativePaste(nonce);}
 };
 Object.defineProperty(window,'CockdexNativeAttachments',{value:Object.freeze(nativeAttachments),configurable:false,writable:false});
 window.addEventListener('pagehide',()=>cancelNativePaste());
 window.addEventListener('blur',()=>cancelNativePaste());
 input.addEventListener('blur',()=>cancelNativePaste());
 document.addEventListener('visibilitychange',()=>{if(document.hidden)cancelNativePaste();});
 input.addEventListener('paste',event=>{let files=[...(event.clipboardData?.items||[])].filter(item=>item.kind==='file').map(item=>item.getAsFile()).filter(Boolean);if(!files.length)files=[...(event.clipboardData?.files||[])];if(!files.length){if(event.isTrusted&&window.pywebview?.api?.read_clipboard_files){const target=selected;fileBusy(target,1);window.pywebview.api.read_clipboard_files().then(async rows=>{const files=(rows||[]).map(row=>new File([Uint8Array.from(atob(row.data),c=>c.charCodeAt(0))],row.name,{type:row.type||'application/octet-stream'}));if(files.length)await uploadFiles(files,target);}).catch(error=>{clientError=error.message;renderState();}).finally(()=>fileBusy(target,-1));}return;}event.preventDefault();const target=selected,canImages=!attach.disabled,canFiles=!fileAttach.disabled,images=files.filter(file=>file.type.startsWith('image/')),other=files.filter(file=>!file.type.startsWith('image/'));if(images.length&&canImages)addImages(images,target);else if(images.length){clientError='Kênh này chưa sẵn sàng gửi ảnh.';renderState();}if(other.length&&canFiles)uploadFiles(other,target);else if(other.length){clientError='Kênh này chưa sẵn sàng gửi tệp.';renderState();}const plain=event.clipboardData.getData('text/plain');if(plain){input.setRangeText(plain,input.selectionStart,input.selectionEnd,'end');input.dispatchEvent(new Event('input'));}});
 composer.prepend(quotePreview);
 const chatTools=el('div',undefined,'control-chat-tools');
 const commandHost=el('div',undefined,'control-command-host');let commandPalette;
 const selectedUI=(id,method,...args)=>{if(id!==selected)throw new Error('Chat đã thay đổi.');const handler=window.chatShell?.[method];if(typeof handler!=='function')throw new Error('Bảng điều khiển chưa sẵn sàng.');return handler(...args);};
 let transcriptDialog;
 function dismissTranscript(){
  if(!transcriptDialog)return;
  const current=transcriptDialog;transcriptDialog=null;
  if(current.open)current.close?.();
  current.remove();
 }
 function openTranscript(id,exportAll){
  const thread=snapshot.threads.find(row=>row.id===id);
  if(!authenticated||!opened||!thread||id!==selected)throw new Error('Chưa có nội dung từ chat đang mở.');
  const rows=[];
  for(const m of thread.messages||[]){
   if(!['user','assistant'].includes(m.role)||m.kind==='collaborator'||m.automation||typeof m.text!=='string')continue;
   const text=m.role==='assistant'&&typeof window.assistantDisplayText==='function'?window.assistantDisplayText(m.text,false):m.text;
   if(text?.trim())rows.push({role:m.role,text});
  }
  const last=rows.findLast(row=>row.role==='assistant');
  if(!exportAll&&!last)throw new Error('Chat chưa có câu trả lời để sao chép.');
  if(!rows.length)throw new Error('Chưa có tin nhắn để xuất.');
  dismissTranscript();
  const title=exportAll?'Xuất đoạn chat đã tải':'Sao chép câu trả lời mới nhất';
  const panel=transcriptDialog=el('dialog',undefined,'cc-dialog cc-transcript');
  panel.setAttribute('aria-label',title);
  const field=el('textarea'),actions=el('div',undefined,'cc-goal-actions'),status=el('div',undefined,'cc-note');
  field.readOnly=true;field.setAttribute('aria-label','Nội dung đã chọn');status.setAttribute('role','status');
  const value=exportAll?rows.map(row=>(row.role==='user'?'## Bạn':'## Codex')+'\n\n'+row.text).join('\n\n'):last.text;
  field.value=value;
  const valid=()=>panel===transcriptDialog&&opened&&authenticated&&selected===id;
  const copy=button('Sao chép',async()=>{
   if(!valid())return;
   try{
    if(navigator.clipboard?.writeText)await navigator.clipboard.writeText(value);
    else{field.focus();field.select();if(!document.execCommand?.('copy'))throw Error();}
    status.textContent='Đã sao chép.';
   }catch{if(valid()){field.focus();field.select();status.textContent='Chọn Sao chép trong menu văn bản để hoàn tất.';}}
  });
  if(exportAll&&typeof window.showSaveFilePicker==='function')actions.append(button('Lưu .md',async event=>{
   if(!valid())return;
   const trigger=event.currentTarget;trigger.disabled=true;
   try{
    const file=await window.showSaveFilePicker({suggestedName:'Cockdex.md',types:[{description:'Markdown',accept:{'text/markdown':['.md']}}]});
    if(!valid())return;
    const stream=await file.createWritable();
    try{if(!valid())return await stream.abort();await stream.write(value);if(!valid())return await stream.abort();await stream.close();status.textContent='Đã lưu tệp.';}
    catch(error){try{await stream.abort();}catch{}throw error;}
   }catch(error){if(error.name!=='AbortError')status.textContent='Không lưu được tệp. Bạn có thể sao chép nội dung.';}
   finally{trigger.disabled=false;}
  }));
  actions.append(copy,button('Đóng',dismissTranscript));
  panel.append(el('h3',title));
  if(exportAll)panel.append(el('p',rows.length+' tin nhắn của bạn và Codex đang được tải trong chat này. Chỉ xuất văn bản, bỏ qua tệp, agent và lệnh.','cc-note'));
  panel.append(field,actions,status);
  panel.onclose=()=>{if(panel===transcriptDialog)dismissTranscript();};
  panel.onclick=event=>{if(event.target!==panel)return;const r=panel.getBoundingClientRect();if(event.clientX<r.left||event.clientX>r.right||event.clientY<r.top||event.clientY>r.bottom)dismissTranscript();};
  chatTools.querySelector('.cockdex-chat-controls').append(panel);
  if(panel.showModal)panel.showModal();else panel.setAttribute('open','');
  copy.focus();
 }
 const nativeControls=window.CockdexChatControls?.mount({host:chatTools,composer,getThreadId:()=>selected,
  request:(path,body)=>request(path.replace(/^\/api\/control\//,''),body),
  onError:()=>{},ui:{copyMessage:id=>openTranscript(id,false),exportTranscript:id=>openTranscript(id,true),openAgents:id=>selectedUI(id,'openThreadTools','agents'),openTimers:id=>selectedUI(id,'openThreadTools','timers'),openRequests:id=>selectedUI(id,'openThreadTools','requests'),openAccounts:id=>selectedUI(id,'openAccounts'),openResume:Object.assign((id,arg)=>selectedUI(id,'openResume',arg),{acceptsArguments:true}),openSettings:id=>selectedUI(id,'openSettings'),newChat:id=>{if(id!==selected)throw new Error('Chat đã thay đổi.');window.monitorControl.newChat();},attachFile:id=>{if(id!==selected)throw new Error('Chat đã thay đổi.');chooseAttachment(uploadInput);},openCommands:()=>commandPalette?commandPalette.open():Promise.reject(new Error('Bảng lệnh chưa tải được.'))}});
 commandPalette=window.CockdexCommandPalette?.mount({input,host:commandHost,getCommands:()=>nativeControls?.getCommands?.()||[],onChoose:async(command,text)=>{const id=selected,value=input.value;if(nativeCommandPending)throw new Error('Đang xử lý một lệnh khác.');if(selectedImages.length||selectedFiles.length||quoteDrafts.has(id))throw new Error('Lệnh chat không nhận ảnh, tệp hoặc trích dẫn.');nativeCommandPending=true;renderState();try{if(await nativeControls.intercept(text)){if(/^\s*\//.test(value)&&selected===id&&input.value===value){input.value='';input.style.height='auto';drafts.delete(id);}clientError='';}}finally{nativeCommandPending=false;renderState();}},onError:error=>{clientError=error.message;renderState();}});
 nativeControls?.setEnabled(false);
 input.oninput=()=>{drafts.set(selected,input.value);input.style.height='auto';const limit=Math.min(160,(window.visualViewport?.height||window.innerHeight)*.25);input.style.height=Math.min(limit,input.scrollHeight)+'px';if(document.activeElement===input){input.scrollTop=input.scrollHeight;input.scrollIntoView?.({block:'nearest',behavior:'auto'});}renderPrimaryAction();};
 function enterToSend(e,form){const touch=/Android|iPhone|iPad/i.test(navigator.userAgent)||matchMedia('(pointer:coarse)').matches;if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing&&e.keyCode!==229&&(!touch||e.ctrlKey||e.metaKey)){e.preventDefault();form.requestSubmit();}}
 input.onkeydown=e=>enterToSend(e,composer);
 composer.onsubmit=async e=>{
  e.preventDefault();renderPrimaryAction();if(nativeCommandPending||send.dataset.action!=='send')return;
  if(/^\s*\//.test(input.value)&&authenticated&&opened&&selected){
   if(!nativeControls){clientError='Điều khiển lệnh chat chưa tải được. Nội dung được giữ lại; hãy tải lại ứng dụng.';renderState();return;}
   if(selectedImages.length||selectedFiles.length||quoteDrafts.has(selected)){clientError='Lệnh chat không nhận ảnh, tệp hoặc trích dẫn. Nội dung đã đính kèm vẫn được giữ.';renderState();return;}
   const target=selected,value=input.value;nativeCommandPending=true;renderState();
   try{if(await nativeControls.intercept(value)){if(selected===target&&input.value===value){input.value='';input.style.height='auto';drafts.delete(target);}clientError='';}}
   catch(error){if(selected===target)clientError=error.message;}
   finally{nativeCommandPending=false;renderState();}return;
  }
  if(!input.value.trim()&&!selectedImages.length&&!selectedFiles.length||send.disabled||pendingSends.has(selected)||uploading.has(selected)||preparingImages.has(selected))return;
  if(selectedFiles.some(file=>file.state!=='ready')){clientError='Bỏ tệp chưa tải được trước khi gửi.';renderState();return;}
  const value=input.value,images=selectedImages.slice(),files=selectedFiles.slice(),id=selected,baseline=new Set([...(snapshot.threads.find(t=>t.id===id)?.messages||[]).map(m=>String(m.id)),...(observedMessages.get(id)||[]).map(m=>m.id)]);
  const quote=quoteDrafts.get(id),echoText=quote?'# Quoted message\n\n'+quote.split('\n').map(line=>'> '+line).join('\n')+'\n\n## My request:\n'+value:value;
  const route=externalRoutes.get(id),viaParent=route?.transport==='desktop-agent-parent';
  if(viaParent&&(!/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(route.parent_thread_id||'')||route.target_agent_id&&route.target_agent_id!==id)){clientError='Chat cha hoặc agent đích đã đổi. Tải lại phiên trước khi gửi.';renderState();return;}
  if(viaParent&&(images.length&&route.can_send_images!==true||files.length&&route.can_upload_files!==true)){clientError='Chat cha chưa sẵn sàng nhận ảnh hoặc tệp đã chọn.';renderState();return;}
  const delivery={state:'sending',text:value,echoText,digest:inputDigest(echoText),quote,images,files,baseline,viaParent,parentThreadId:viaParent?route.parent_thread_id:null,key:crypto.randomUUID?crypto.randomUUID():randomUUID()};
  outboxes.set(id,[...(outboxes.get(id)||[]).filter(item=>item.state!=='failed'||item.text!==value),delivery]);pendingSends.set(id,delivery);renderState();
  try{const result=await act({action:'send',thread_id:id,text:echoText,...(viaParent?{expected_parent_thread_id:route.parent_thread_id,expected_agent_thread_id:id}:{}),...(images.length?{images}:{}),...(files.length?{attachments:files.map(file=>file.id)}:{})});if(viaParent&&(result.transport!=='desktop-agent-parent'||result.accepted!==true||result.parent_thread_id!==route.parent_thread_id||result.target_agent_id!==id)){const error=new Error('Chưa xác nhận được chat cha đã nhận yêu cầu; không gửi lại tự động.');error.status=504;throw error;}delivery.state=viaParent?'routed':'accepted';pendingSends.delete(id);imageDrafts.delete(id);fileDrafts.delete(id);quoteDrafts.delete(id);if(selected===id&&input.value===value){input.value='';input.style.height='auto';selectedImages=[];selectedFiles=[];renderAttachmentPreview();renderQuote();}drafts.delete(id);observeMessages(id,observedMessages.get(id)||[],true);}
  catch(error){delivery.state=uncertain(error)?'uncertain':'failed';delivery.error=error.message;if(delivery.state!=='uncertain')pendingSends.delete(id);}
  finally{renderState();}
 };
 function observeMessages(id,entries,normalized=false){
  const messages=normalized?entries:entries.filter(m=>m.kind==='user'||m.role==='user').map(m=>({id:String(m.sequence??m.id),text:m.text,text_digest:m.text_digest,request_digest:m.request_digest,attachment_names:m.attachment_names,image_count:m.image_count||m.images?.length||0,provisional:m.provisional}));
  observedMessages.delete(id);observedMessages.set(id,messages.slice(-80));while(observedMessages.size>8)observedMessages.delete(observedMessages.keys().next().value);
  const outbox=outboxes.get(id)||[],claimed=new Set(),remaining=outbox.filter(item=>{if(item.viaParent)return true;const expected=item.echoText??item.text;const echo=messages.find(m=>!m.provisional&&(item.files?.length?(m.request_digest===item.digest&&item.files.length===m.attachment_names?.length&&item.files.every(file=>m.attachment_names.includes(file.name))||String(m.text).endsWith('## My request:\n'+expected)&&item.files.every(file=>String(m.text).includes('## '+file.name+': '))):(m.text_digest===item.digest||m.text===expected))&&(m.image_count||0)===(item.images?.length||0)&&!item.baseline.has(m.id)&&!claimed.has(m.id));if(!echo)return true;claimed.add(echo.id);return false;});
  for(const item of remaining)for(const messageId of claimed)item.baseline.add(messageId);
  if(remaining.length!==outbox.length){if(remaining.length)outboxes.set(id,remaining);else outboxes.delete(id);if(pendingSends.get(id)?.state==='uncertain'&&!remaining.includes(pendingSends.get(id))){pendingSends.delete(id);clientError='';}}
  if(id===selected)renderOutbox();
 }
 function renderOutbox(){
  const items=outboxes.get(selected)||[],keys=new Set(items.map(item=>item.key));
  for(const n of timeline.querySelectorAll('.control-outgoing'))if(!keys.has(n.dataset.delivery))n.remove();
  for(const item of items){let n=[...timeline.querySelectorAll('.control-outgoing')].find(n=>n.dataset.delivery===item.key);if(!n){n=el('div',undefined,'control-message user control-outgoing');n.dataset.delivery=item.key;if(item.quote)n.append(el('blockquote',item.quote,'control-outgoing-quote'));const textNode=el('div',item.text,'control-outgoing-text');if(item.images?.length){const images=el('div',undefined,'control-outgoing-images');for(const source of item.images){const image=el('img');image.src=source;image.alt='Ảnh đã chọn';images.append(image);}n.append(images);}for(const file of item.files||[])n.append(el('div','📎 '+file.name,'control-outgoing-file'));n.append(textNode,el('div','','control-delivery-status'));timeline.insertBefore(n,timeline.querySelector('.control-request')||activity.parentNode===timeline&&activity||null);}
   n.dataset.deliveryState=item.state;const status=n.lastChild;status.setAttribute('role','status');status.setAttribute('aria-live','polite');const label=item.state==='sending'?(item.agentOperation==='interrupt'?'Đang gửi yêu cầu dừng tới chat cha…':item.viaParent?'Đang gửi yêu cầu tới chat cha…':'Đang gửi…'):item.state==='routed'?(item.agentOperation==='interrupt'?'Chat cha đã nhận yêu cầu · chưa xác nhận agent đã dừng':'Đã gửi yêu cầu tới chat cha'):item.state==='accepted'?'Desktop đã nhận · đang đồng bộ hội thoại…':item.state==='uncertain'?'Chưa xác định kết quả · không gửi lại tự động':'Chưa gửi được · '+(item.error||'thử lại');
   if(status.dataset.state!==item.state||status.dataset.label!==label){status.dataset.state=item.state;status.dataset.label=label;status.replaceChildren();if(item.state==='sending'){const spinner=el('i',undefined,'spinner');spinner.setAttribute('aria-hidden','true');status.append(spinner);}status.append(el('span',label));if(item.state==='routed')status.append(document.createTextNode(' · '),parentChatLink(item.parentThreadId));}
  }
 }
 function parentChatLink(id,label='Mở chat cha'){const link=el('a',label);if(typeof id==='string'&&/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(id)){link.href='#s='+id;link.onclick=event=>{if(window.chatShell?.choose){event.preventDefault();window.chatShell.choose(id);}};}return link;}
 async function request(path,body,readController){const payload=body?JSON.stringify(body):undefined,limit=path==='upload'?UPLOAD_BODY_BYTES:MESSAGE_BODY_BYTES;if(payload&&new Blob([payload]).size>limit){const error=new Error('Nội dung gửi vượt khung truyền '+(limit/1024/1024)+' MiB. Giảm dung lượng nội dung/ảnh/tệp rồi thử lại.');error.status=413;throw error;}const controller=readController||new AbortController(),timeout=setTimeout(()=>controller.abort(),45000);try{const r=await fetch('/api/control/'+path,{method:body?'POST':'GET',headers:body?{'Content-Type':'application/json','X-Monitor-CSRF':csrf}:{},body:payload,credentials:'same-origin',cache:'no-store',signal:controller.signal});const data=await r.json();if(!r.ok){const err=new Error(data.error||'Không thực hiện được');err.status=r.status;throw err;}return data;}finally{clearTimeout(timeout);}}
 function clearSession(){dismissTranscript();sessionGeneration++;authenticated=false;csrf='';nativeControls?.setEnabled(false);commandPalette?.setEnabled(false);clearSearchContext(false);window.dispatchEvent(new CustomEvent('monitor-auth-state'));}
 function requireSessionGeneration(generation){if(generation!==sessionGeneration)throw new Error('Phiên kết nối đã thay đổi. Thử lại thao tác.');}
 async function authenticate(code){const generation=sessionGeneration,result=await request('login',code?{code}:{});requireSessionGeneration(generation);csrf=result.csrf;authenticated=true;invalidate();}
 async function initialize(present=true){
  if(present)initializePresentation=true;
  if(!initializing){const prior={local,authenticated,csrf},generation=sessionGeneration;initializing=(async()=>{
   try{
    const s=await request('status');requireSessionGeneration(generation);local=s.local;authenticated=s.authenticated;csrf=s.csrf||'';
    if(local&&!authenticated)await authenticate();
    if(!local&&!authenticated&&!opened){opened=true;overlay.hidden=false;document.body.classList.add('modal-open');dialog.focus({preventScroll:true});}
    if(opened){if(!authenticated)showLogin();else if(initializePresentation||!prior.authenticated)showIntent();}
   }catch(error){if(error.status===401){clearSession();if(opened)showLogin();}else if(generation===sessionGeneration&&initializePresentation&&opened)showError(error.message);throw error;}
   finally{
    const refresh=initializePresentation||local!==prior.local||authenticated!==prior.authenticated||csrf!==prior.csrf;
    initializePresentation=false;initializing=null;if(refresh)poll();
   }
  })();}
  // A coalesced explicit open must still present its latest intent. Utility
  // callers revalidate the same session without replacing an active form.
  try{return await initializing;}catch(error){if(!present)throw error;}
 }
 async function sessionRequest(path,body){
  const generation=sessionGeneration;await initialize(false);requireSessionGeneration(generation);
  try{return await request(path,body);}catch(error){if(error.status===401){clearSession();if(opened)showLogin();}throw error;}
 }
 function showIntent(){const intent=modalIntent;modalIntent='';if(intent==='create')showCreate();else if(intent==='pair'&&local)showPair();else showChat();}
 async function act(data){const operation_id=crypto.randomUUID?crypto.randomUUID():randomUUID(),thread=snapshot.threads.find(item=>item.id===data.thread_id),route=externalRoutes.get(data.thread_id),parentSend=route?.transport==='desktop-agent-parent'&&data.action==='send',pending=data.action==='respond'&&snapshot.pending.find(item=>item.key===data.request_key&&item.thread_id===data.thread_id),transport=parentSend?route.transport:pending?.transport||(thread?.external?'shared-cli-daemon':route?.transport),external=parentSend||['desktop-relay','desktop-async-relay','desktop-question','desktop-permission-hook','cockdex-human-input'].includes(pending?.transport)||thread?.external||!thread&&(route?.can_send&&data.action==='send'||route?.can_interrupt===true&&data.action==='interrupt');try{const result=await request(external?'external/action':'action',{...data,...(external?{transport}:{}),operation_id});clientError='';invalidate();await poll();return result;}catch(e){clientError=e.name==='AbortError'?'Chưa xác định kết quả. Kiểm tra phiên trước khi gửi lại.':e.message;stateLine.textContent=clientError;throw e;}}
 function observeThreadState(id,status){if(typeof id!=='string'||typeof status!=='string')return;const prior=observedThreadStates.get(id);observedThreadStates.set(id,status);while(observedThreadStates.size>256)observedThreadStates.delete(observedThreadStates.keys().next().value);if(status!=='running'){pendingInterrupts.delete(id);if(parentStopRequests.get(id)?.state!=='uncertain')parentStopRequests.delete(id);}if(id===selected){if(prior!==status&&nativeControls?.refresh&&(prior==='running'||['failed','blocked','cancelled','stopped','interrupted'].includes(status)))void nativeControls.refresh().finally(()=>{if(id===selected)renderPrimaryAction();});renderState();}}
 async function requestParentStop(){
  const id=selected,route=externalRoutes.get(id),status=snapshot.threads.find(item=>item.id===id)?.status||observedThreadStates.get(id);
  if(route?.transport!=='desktop-agent-parent'||route.can_request_agent_interrupt!==true||status!=='running'||pendingSends.has(id)||parentStopRequests.has(id))return;
  if(!/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(route.parent_thread_id||'')||route.target_agent_id&&route.target_agent_id!==id){clientError='Chat cha hoặc agent đích đã đổi. Tải lại phiên trước khi gửi.';renderState();return;}
  const delivery={state:'sending',text:'Yêu cầu dừng agent qua chat cha',agentOperation:'interrupt',images:[],files:[],baseline:new Set(),viaParent:true,parentThreadId:route.parent_thread_id,key:randomUUID()};
  parentStopRequests.set(id,delivery);pendingSends.set(id,delivery);outboxes.set(id,[...(outboxes.get(id)||[]),delivery]);renderState();
  try{const result=await act({action:'send',agent_operation:'interrupt',thread_id:id,text:'',expected_parent_thread_id:route.parent_thread_id,expected_agent_thread_id:id});if(result.transport!=='desktop-agent-parent'||result.accepted!==true||result.parent_thread_id!==route.parent_thread_id||result.target_agent_id!==id||result.agent_operation!=='interrupt'||result.parent_admission_only!==true){const error=new Error('Chưa xác nhận chat cha đã nhận yêu cầu dừng; không gửi lại tự động.');error.status=504;throw error;}delivery.state='routed';pendingSends.delete(id);}
  catch(error){delivery.state=uncertain(error)?'uncertain':'failed';delivery.error=error.message;if(delivery.state!=='uncertain'){pendingSends.delete(id);parentStopRequests.delete(id);}}
  finally{if(pendingSends.get(id)===delivery)pendingSends.delete(id);renderState();}
 }
 function agentStopState(){const route=externalRoutes.get(selected),status=snapshot.threads.find(item=>item.id===selected)?.status||observedThreadStates.get(selected),delivery=parentStopRequests.get(selected);return{thread_id:selected,available:route?.transport==='desktop-agent-parent'&&route.can_request_agent_interrupt===true&&status==='running',disabled:!!delivery||pendingSends.has(selected),state:delivery?.state||''};}
 async function stopTurn(){const id=selected,thread=snapshot.threads.find(item=>item.id===id),route=externalRoutes.get(id),status=thread?.status||observedThreadStates.get(id);if(status!=='running'||pendingInterrupts.has(id)||(!thread&&route?.can_interrupt!==true))return;pendingInterrupts.set(id,'sending');renderState();try{await act({action:'interrupt',thread_id:id});if(pendingInterrupts.has(id))pendingInterrupts.set(id,'accepted');}catch(error){if(uncertain(error)){if(pendingInterrupts.has(id))pendingInterrupts.set(id,'uncertain');}else pendingInterrupts.delete(id);}finally{if(id===selected)renderState();}}
 async function connectExternal(id){
  if(!id||externalDiscovering.has(id))return;externalDiscovering.add(id);const selectionEpoch=externalSelectionEpoch;
  const current=()=>id===selected&&selectionEpoch===externalSelectionEpoch;
  try{
   const route=await request('external/capabilities?thread_id='+encodeURIComponent(id));
   if(!current())return;
   if(typeof route?.can_send!=='boolean')throw new Error('Không đọc được khả năng kết nối.');
   if(route.transport==='cockpit')await request('action',{action:'attach',thread_id:id,operation_id:crypto.randomUUID?crypto.randomUUID():randomUUID()});
   else if(route.can_respond&&route.transport==='shared-cli-daemon')await request('external/action',{action:'connect',thread_id:id,transport:route.transport,operation_id:crypto.randomUUID?crypto.randomUUID():randomUUID()});
   if(!current())return;
   externalRoutes.set(id,route);invalidate();clientError='';delete timeline._emptySignature;render();await poll();
  }
  catch(error){if(!current())return;externalRoutes.set(id,{can_send:false,reason:error.message||'Chưa kết nối được hội thoại.'});clientError=error.message;}
  finally{externalDiscovering.delete(id);if(id===selected){delete timeline._emptySignature;render();}}
 }
 function randomUUID(){const a=crypto.getRandomValues(new Uint8Array(16));a[6]=(a[6]&15)|64;a[8]=(a[8]&63)|128;const h=[...a].map(v=>v.toString(16).padStart(2,'0')).join('');return h.slice(0,8)+'-'+h.slice(8,12)+'-'+h.slice(12,16)+'-'+h.slice(16,20)+'-'+h.slice(20);}
 function dialogTitle(title){setText(heading,title);dialog.setAttribute('aria-label',title);}
 function pairPhone(id=''){
  const target=/^[0-9a-f]{64}$/.test(id)?id:'';
  if(window.CockdexNavigation?.defer(()=>pairPhone(target)))return;
  if(window.CockdexNavigation&&!window.CockdexNavigation.openLayer('pair',target))return;
  pairTarget=target;
  if(pairTarget)lastPairRequest=pairTarget;
  modalIntent='pair';open();
 }
 function presentPair(data){
  if(!local)return;
  const id=data.latest_pair_request||'';
  if(!id){lastPairRequest='';return;}
  if(id===lastPairRequest||document.hidden)return;
  if(opened&&presentation==='modal'){
   if(mode==='pair'&&(!pairTarget||pairTarget===id))lastPairRequest=id;
   return;
  }
  pairPhone(id);
 }
 function open(id='',key=''){previousFocus=document.activeElement;presentation='modal';dialogTitle('Điều khiển Codex');if(main.parentNode!==body)body.append(main);opened=true;invalidate();overlay.hidden=false;document.body.classList.add('modal-open');requestTarget=key;if(id)select(id);mode='';dialog.focus({preventScroll:true});if(authenticated)showIntent();else initialize();poll();}
 function close(){
  dismissTranscript();
  const leaveCreateHistory=createHistory&&history.state?.cockpitNewChat;
  const leaveCreateLayer=modalIntent==='create'||mode==='create';
  const leavePair=modalIntent==='pair'||mode==='pair';
  const leavePairTarget=pairTarget;
  createHistory=false;
  modalIntent='';pairTarget='';pairEpoch++;clearTimeout(pairTimer);overlay.hidden=true;
  if(embeddedHost){presentation='inline';opened=true;if(main.parentNode!==embeddedHost)embeddedHost.replaceChildren(main);if(authenticated)showChat();else showLogin();}else{opened=false;nativeControls?.setEnabled(false);commandPalette?.setEnabled(false);}
  if(!document.getElementById('overlay')||document.getElementById('overlay').hidden)document.body.classList.remove('modal-open');
  previousFocus?.focus?.({preventScroll:true});
  if(leaveCreateHistory)history.back();
  if(leaveCreateLayer)window.CockdexNavigation?.closeLayer('create');
  if(leavePair)window.CockdexNavigation?.closeLayer('pair',leavePairTarget);
  poll();
 }
 window.addEventListener('popstate',()=>{if(createHistory&&!history.state?.cockpitNewChat)close();});
 function embed(host,id){embeddedHost=host;if(opened&&presentation==='modal'&&(mode==='pair'||modalIntent==='pair'))return;presentation='inline';opened=true;overlay.hidden=true;document.body.classList.remove('modal-open');if(main.parentNode!==host)host.replaceChildren(main);if(selected!==id)select(id);if(authenticated)showChat();else initialize();invalidate();poll();}

 function select(id){if(selected!==id){dismissTranscript();clearSearchContext(false);commandPalette?.close();cancelNativePaste();statePollController?.abort();externalSelectionEpoch++;drafts.set(selected,input.value);imageDrafts.set(selected,selectedImages);fileDrafts.set(selected,selectedFiles);selected=id;selectedImages=imageDrafts.get(id)||[];selectedFiles=fileDrafts.get(id)||[];renderAttachmentPreview();renderQuote();input.value=drafts.get(id)||'';input.style.height='auto';messageNodes.clear();requestNodes.clear();timeline.replaceChildren();invalidate();queued=true;}if(opened&&authenticated)showChat();const owned=snapshot.threads.find(item=>item.id===id);if(owned?.external&&owned.status==='disconnected')connectExternal(id);}
 function showError(text){main.replaceChildren(el('div',text,'control-error'));}
 function deviceLabel(){
  const ua=navigator.userAgent||'',match=ua.match(/(?:Cockdex|CodexCockpit)Device\/([A-Za-z0-9_-]+)/);
  if(match)try{let encoded=match[1].replace(/-/g,'+').replace(/_/g,'/');encoded+='='.repeat((4-encoded.length%4)%4);const value=decodeURIComponent([...atob(encoded)].map(c=>'%'+c.charCodeAt(0).toString(16).padStart(2,'0')).join('')).replace(/[\x00-\x1f\x7f]/g,' ').replace(/\s+/g,' ').trim();if(value)return value.slice(0,40);}catch{}
  const model=ua.match(/Android[^;]*;\s*([^;)]+?)\s+Build\//);if(model)return model[1].trim().slice(0,40);
  if(/iPad/.test(ua))return 'iPad';if(/iPhone/.test(ua))return 'iPhone';if(/Android/.test(ua))return 'Android';if(/Windows/.test(ua))return 'Windows';if(/Macintosh/.test(ua))return 'Mac';return navigator.platform||'Thiết bị';
 }
 function showLogin(){nativeControls?.setEnabled(false);window.CockdexStartup?.complete();mode='login';pairEpoch++;clearTimeout(pairTimer);sidebar.hidden=true;createButton.hidden=pairButton.hidden=true;const form=el('form',undefined,'control-login'),label=el('label','Tên thiết bị'),name=el('input'),note=el('p','Gửi yêu cầu rồi chọn Cho phép điện thoại này trên máy tính. Chỉ cần ghép một lần.');name.value=deviceLabel();name.maxLength=40;name.setAttribute('aria-label','Tên điện thoại');label.append(name);const b=el('button','Yêu cầu kết nối','control-primary'),error=el('div','','control-error'),state=el('p','');b.type='submit';form.append(note,label,b,state,error);form.onsubmit=async e=>{e.preventDefault();b.disabled=true;const epoch=++pairEpoch,nonce=[...crypto.getRandomValues(new Uint8Array(32))].map(v=>v.toString(16).padStart(2,'0')).join('');try{const result=await request('pair/request',{nonce,label:name.value});if(epoch!==pairEpoch)return;mode='pair-wait';setText(state,'Đang chờ máy tính cho phép…');const check=async()=>{if(epoch!==pairEpoch||mode!=='pair-wait'||!opened)return;try{const status=await request('pair/status',{request_id:result.request_id,nonce});if(epoch!==pairEpoch)return;if(status.state==='approved'){const claimed=await request('pair/claim',{request_id:result.request_id,nonce});if(epoch!==pairEpoch)return;csrf=claimed.csrf;authenticated=true;invalidate();if(window.chatShell&&!modalIntent){close();if(/(?:Cockdex|CodexCockpit)Device\//.test(navigator.userAgent))location.reload();else window.refresh?.();}else{showIntent();poll();}return;}if(status.state==='rejected')throw new Error('Máy tính đã từ chối kết nối.');pairTimer=setTimeout(check,1000);}catch(e){if(epoch!==pairEpoch)return;mode='login';setText(error,e.message);setText(state,'');b.disabled=false;}};check();}catch(e){if(epoch===pairEpoch){setText(error,e.message);b.disabled=false;}}};main.replaceChildren(form);}
 function showPair(){nativeControls?.setEnabled(false);
  if(window.CockdexNavigation?.defer(showPair))return;
  if(window.CockdexNavigation&&!window.CockdexNavigation.openLayer('pair',pairTarget))return;
  mode='pair';dialogTitle('Ghép điện thoại');
  const epoch=++pairEpoch,target=pairTarget;
  clearTimeout(pairTimer);sidebar.hidden=true;createButton.hidden=pairButton.hidden=true;
  const root=el('div',undefined,'control-pair'),list=el('div'),status=el('p','Đang tải yêu cầu ghép nối…'),error=el('div','','control-error');
  status.setAttribute('role','status');
  const showAll=button('Xem tất cả yêu cầu',()=>{pairTarget='';showPair();});
  showAll.hidden=!target;
  root.append(status,list,error,showAll,button('Quay lại',close));main.replaceChildren(root);
  const nodes=new Map();
  let refreshing=false,needsRefresh=false,handled='';
  const active=()=>mode==='pair'&&opened&&epoch===pairEpoch;
  const refresh=async()=>{
   clearTimeout(pairTimer);
   if(!active())return;
   if(refreshing){needsRefresh=true;return;}
   refreshing=true;
   try{
    const data=await request('pair/requests');
    if(!active())return;
    const items=data.requests.filter(item=>item.state!=='rejected'&&(!target||item.request_id===target));
    const ids=new Set(items.map(item=>item.request_id));
    for(const item of items){
     let row=nodes.get(item.request_id);
     if(!row){
      row=el('section',undefined,'control-pair-request');
      const title=el('h3',item.label),state=el('p'),actions=el('div',undefined,'control-actions');
      const decide=async decision=>{
       for(const b of actions.querySelectorAll('button'))b.disabled=true;
       try{
        await request('pair/approve',{request_id:item.request_id,decision});
        handled=decision==='approve'?'Đã cho phép điện thoại kết nối.':'Đã từ chối yêu cầu.';
        await refresh();poll();
       }catch(e){
        if(!active())return;
        setText(error,e.message);
        for(const b of actions.querySelectorAll('button'))b.disabled=false;
       }
      };
      actions.append(button('Cho phép điện thoại này',()=>decide('approve'),'control-primary'),
                     button('Từ chối',()=>decide('reject')));
      row.append(title,state,actions);row._state=state;row._actions=actions;
      nodes.set(item.request_id,row);list.append(row);
     }
     setText(row._state,item.state==='approved'?'Đã cho phép · đang kết nối':'Đang chờ bạn cho phép');
     setHidden(row._actions,item.state!=='pending');
    }
    for(const [id,row]of nodes)if(!ids.has(id)){row.remove();nodes.delete(id);}
    setText(status,items.length?'':handled||(target?'Yêu cầu này đã được xử lý hoặc hết hạn.':
     'Chưa có yêu cầu. Mở Cockdex trên điện thoại và chọn Yêu cầu kết nối.'));
    setText(error,'');
   }catch(e){
    if(active()){
     setText(status,'');
     setText(error,e instanceof TypeError?'Mất kết nối với Cockdex trên máy tính. Đang thử lại…':e.message);
    }
   }finally{
    refreshing=false;
    if(active()){
     pairTimer=setTimeout(refresh,needsRefresh?0:1000);
     needsRefresh=false;
    }
   }
  };
  refresh();
 }
 function showCreate(){nativeControls?.setEnabled(false);
  if(window.CockdexNavigation?.defer(showCreate))return;
  if(window.CockdexNavigation&&!window.CockdexNavigation.openLayer('create'))return;
  mode='create';sidebar.hidden=true;createButton.hidden=true;pairButton.hidden=true;
  dialogTitle('Chat mới');
  if(!window.CockdexNavigation&&window.chatShell&&presentation==='modal'&&!createHistory){
   history.pushState({...history.state,cockpitNewChat:true},'');
   createHistory=true;
  }
  const form=el('form',undefined,'control-create'),welcome=el('h3','Bạn muốn làm gì?'),first=el('textarea'),context=el('details',undefined,'control-create-context'),summary=el('summary'),folders=el('select'),error=el('div','','control-error'),submit=el('button','Gửi','control-primary'),createStatus=el('p','','control-create-status');createStatus.setAttribute('role','status');
  first.placeholder='Nhắn cho Codex…';first.setAttribute('aria-label','Tin nhắn đầu tiên');first.rows=4;first.required=true;first.maxLength=32000;submit.type='submit';
  const contextProvider=window.chatShell?.selectedContext,selectedContext=typeof contextProvider==='function'?contextProvider():undefined,current=typeof contextProvider==='function'?selectedContext:snapshot.threads.find(t=>t.id===selected),known=new Map();for(const thread of snapshot.threads)if(typeof thread.cwd==='string'&&thread.cwd)known.set(thread.cwd,thread.cwd.split(/[\\/]/).filter(Boolean).at(-1)||thread.cwd);if(typeof current?.cwd==='string'&&current.cwd)known.set(current.cwd,current.project||current.cwd.split(/[\\/]/).filter(Boolean).at(-1)||current.cwd);
  const outside=el('option','Ngoài dự án');outside.value='';folders.append(outside);for(const[path,label]of known){const option=el('option',label);option.value=path;folders.append(option);}folders.value=current?.cwd&&known.has(current.cwd)?current.cwd:'';folders.setAttribute('aria-label','Thư mục làm việc');
  const updateContext=()=>setText(summary,folders.value?(known.get(folders.value)||'Thư mục đã chọn'):'Ngoài dự án');folders.onchange=updateContext;updateContext();context.append(summary,folders);
  if(window.pywebview?.api?.pick_folder){const pick=button('Chọn thư mục…',async()=>{pick.disabled=true;try{const choice=await window.pywebview.api.pick_folder();if(choice?.cwd){known.set(choice.cwd,choice.cwd.split(/[\\/]/).filter(Boolean).at(-1)||choice.cwd);if(![...folders.options].some(o=>o.value===choice.cwd)){const option=el('option',known.get(choice.cwd));option.value=choice.cwd;folders.append(option);}folders.value=choice.cwd;updateContext();}setText(error,'');}catch(e){setText(error,e.message||'Không mở được cửa sổ chọn thư mục.');}finally{pick.disabled=false;}});context.append(pick);}
  form.append(welcome,first,context,submit,createStatus,button('Quay lại',()=>window.chatShell?close():showChat()),error);let creating=false,uncertainCreate=false;
  first.onkeydown=e=>enterToSend(e,form);
  form.onsubmit=async e=>{e.preventDefault();const value=first.value;if(creating||uncertainCreate||!value.trim())return;creating=true;submit.disabled=true;setText(createStatus,'Đang mở cuộc trò chuyện…');let created=false;try{const result=await act({action:'create',text:value,...(folders.value?{cwd:folders.value}:{})});created=true;if(!snapshot.threads.some(t=>t.id===result.thread_id))snapshot.threads.push({id:result.thread_id,title:value.trim().split(/\r?\n/)[0].slice(0,80),status:'idle',messages:[]});select(result.thread_id);input.value=value;drafts.set(result.thread_id,value);if(window.chatShell){window.dispatchEvent(new CustomEvent('monitor-control-select',{detail:{thread_id:result.thread_id}}));close();}else showChat();composer.requestSubmit();poll();}catch(e){setText(error,e.message);if(!created&&uncertain(e)){uncertainCreate=true;setText(error,'Chưa xác định chat đã được tạo chưa. Kiểm tra danh sách trước khi thử lại.');}}finally{creating=false;submit.disabled=uncertainCreate;if(!uncertainCreate)setText(createStatus,'');}};
  main.replaceChildren(form);first.focus({preventScroll:true});
 }
 function syncTranscriptHost(){
  if(mode!=='chat')return false;
  const scroll=presentation==='inline'&&embeddedHost?.id==='readonly-detail'&&!document.getElementById('detail')?.hidden?document.querySelector('#detail .detail-scroll'):null;
  const target=mode==='chat'&&scroll?scroll:main;
  const moved=timeline.parentNode!==target;
  if(moved){if(target===main)main.prepend(timeline);else target.append(timeline);}
  timeline.classList.toggle('transcript-controls',target!==main);
  return moved;
 }
 function showChat(){mode='chat';dialogTitle('Điều khiển Codex');sidebar.hidden=presentation==='inline';createButton.hidden=false;pairButton.hidden=!local;if(!main.contains(composer))main.replaceChildren(timeline,pickerNotice,parentRouteNote,stateLine,chatTools,commandHost,composer);nativeControls?.setEnabled(opened&&authenticated);commandPalette?.setEnabled(opened&&authenticated);void nativeControls?.select(selected);syncTranscriptHost();render();}
 function render(){renderThreads();if(mode!=='chat')return;renderMessages();renderRequests();renderState();}
 function renderThreads(){const ids=new Set();for(const t of snapshot.threads){ids.add(t.id);let b=threadNodes.get(t.id);if(!b){b=button('',()=>{select(t.id);poll();});b.append(el('span'),el('small'));threadNodes.set(t.id,b);sidebar.append(b);}setText(b.firstChild,t.title);const pending=snapshot.pending.filter(r=>r.thread_id===t.id).length;setText(b.lastChild,pending?'Cần trả lời · '+pending:statusLabels[t.status]||t.status);const current=String(t.id===selected);if(b.getAttribute('aria-current')!==current)b.setAttribute('aria-current',current);}for(const [id,b]of threadNodes)if(!ids.has(id)){b.remove();threadNodes.delete(id);}if(!selected&&snapshot.threads.length&&!window.chatShell)select(snapshot.threads[0].id);}
 function clearSearchContext(renderCurrent=true){if(!searchContext)return;const previous=searchContext;searchContext=null;previous.root.remove();for(const[node,hidden]of previous.hidden)if(node.isConnected)node.hidden=hidden;if(renderCurrent){renderMessages();renderRequests();renderState();}}
 function showSearchContext(thread_id,fragment){if(thread_id!==selected||!opened||!authenticated||!snapshot.threads.some(t=>t.id===thread_id)||!fragment||fragment.ownerDocument!==document||![1,11].includes(fragment.nodeType))throw new Error('Ngữ cảnh tìm kiếm không khớp chat đang mở.');clearSearchContext(false);const root=el('section',undefined,'control-search-context'),back=button('Về hiện tại',()=>clearSearchContext(),'control-search-return');root.append(back,fragment);const hidden=new Map();for(const node of messageNodes.values()){hidden.set(node,node.hidden);node.hidden=true;}searchContext={thread_id,root,hidden};timeline.prepend(root);return true;}
 function renderMessages(){
  if(searchContext?.thread_id===selected)return;
  const t=snapshot.threads.find(t=>t.id===selected);
  if(!t){
   const route=externalRoutes.get(selected),prior=timeline.querySelector('.control-empty');
   if(route?.can_send){prior?.remove();return;}
   const signature=JSON.stringify([selected,snapshot.candidate,route]);
   if(timeline._emptySignature!==signature||!prior){
    timeline._emptySignature=signature;
    const empty=el('div',undefined,'control-empty');
    const message=route?.reason||(selected?'Đang mở hội thoại…':'Bắt đầu cuộc trò chuyện mới.');
    empty.append(el('p',message));
    if(selected&&!route&&!externalDiscovering.has(selected)){
     const target=selected;queueMicrotask(()=>connectExternal(target));
    }
    if(selected&&route)empty.append(button('Thử lại',()=>{externalRoutes.delete(selected);connectExternal(selected);},'external-retry'));
    if(prior)prior.replaceWith(empty);else timeline.prepend(empty);
   }
   return;
  }

  observeMessages(selected,t.messages||[]);
  timeline.querySelector('.control-empty')?.remove();const follow=timeline.scrollHeight-timeline.scrollTop-timeline.clientHeight<70,ids=new Set(),messages=typeof withoutProjectedSendTools==='function'?withoutProjectedSendTools(t.messages||[],selected):t.messages||[];
  for(const [index,m]of messages.entries()){ids.add(m.id);let n=messageNodes.get(m.id);if(!n){n=el('div',undefined,'control-message '+m.role);n.dataset.message=m.id;messageNodes.set(m.id,n);timeline.insertBefore(n,timeline.querySelector('.control-request')||timeline.querySelector('.control-activity'));if(!matchMedia('(prefers-reduced-motion: reduce)').matches)n.animate?.([{opacity:0,transform:'translateY(5px)'},{opacity:1,transform:'translateY(0)'}],{duration:170});}
   const collaborator=m.kind==='collaborator'||m.role==='collaborator',typed=(collaborator||m.role==='provider_notice'||m.automation?.kind==='heartbeat')&&typeof renderUnit==='function';
   if(typed){
    const signature=JSON.stringify(m);
    if(n._typedSignature!==signature){
     const unit={...m,kind:collaborator?'collaborator':m.role,message_id:m.message_id||m.id},rendered=renderUnit(unit,selected,'control');
     if(m.images?.length){const group=el('div',undefined,'control-outgoing-images');for(const source of m.images){if(!String(source).startsWith('data:image/'))continue;const image=el('img');image.src=source;image.alt='Ảnh đính kèm';group.append(image);}if(group.childNodes.length){const bubble=rendered.matches('.chat-message')?rendered:rendered.querySelector('.chat-message');if(bubble)bubble.insertBefore(group,bubble.querySelector(':scope > .chat-markdown'));}}
     n.className='control-message control-typed-message';n.replaceChildren(rendered);n._typedSignature=signature;n._messageText=undefined;n._raw=undefined;
    }
    continue;
   }
   if(n._typedSignature!==undefined){n.replaceChildren();n.className='control-message '+m.role;delete n._typedSignature;n._messageText=undefined;n._raw=undefined;}
   const streaming=m.role==='assistant'&&t.status==='running'&&index===messages.length-1,raw=m.role!=='assistant'||streaming||typeof renderMarkdown!=='function',shown=m.role==='assistant'&&typeof window.assistantDisplayText==='function'?window.assistantDisplayText(m.text,streaming):m.text;
   if(n._messageText!==shown||n._raw!==raw){if(raw&&n._raw===true&&n.firstChild?.nodeType===3&&shown.startsWith(n._messageText||''))n.firstChild.appendData(shown.slice((n._messageText||'').length));else if(raw)n.textContent=shown;else n.replaceChildren(renderMarkdown(shown));n._messageText=shown;n._raw=raw;}
   if(m.images?.length&&!n.querySelector('.control-outgoing-images')){const group=el('div',undefined,'control-outgoing-images');for(const source of m.images){if(!String(source).startsWith('data:image/'))continue;const image=el('img');image.src=source;image.alt='Ảnh đính kèm';group.append(image);}n.prepend(group);}
  }
  for(const[id,n]of messageNodes)if(!ids.has(id)){n.remove();messageNodes.delete(id);}if(follow&&timeline.scrollHeight-timeline.scrollTop-timeline.clientHeight>1)timeline.scrollTop=timeline.scrollHeight;
 }
 function renderState(){const t=snapshot.threads.find(t=>t.id===selected),route=externalRoutes.get(selected),external=!t&&route?.can_send,pending=snapshot.pending.some(r=>r.thread_id===selected),blocking=snapshot.pending.some(r=>r.thread_id===selected&&r.transport!=='desktop-question'),sending=pendingSends.get(selected),canSend=!!t||external,enabled=canSend||!t&&route?.can_interrupt===true,preparing=preparingImages.has(selected),loading=uploading.has(selected)||preparing,status=t?.status||observedThreadStates.get(selected),stopping=pendingInterrupts.get(selected);setDisabled(send,!canSend||blocking||!!sending||loading||nativeCommandPending);setDisabled(input,!canSend||blocking||!!sending);setDisabled(fileAttach,!canSend||blocking||!!sending||loading);setDisabled(attach,!canSend||blocking||!!sending||loading||!(t&&!t.external||route?.can_send_images));setHidden(stop,status!=='running'||!t&&route?.can_interrupt!==true);setDisabled(stop,!!stopping);if(enabled)setText(stateLine,clientError||snapshot.notification_error||snapshot.error||(stopping==='sending'?'Đang gửi yêu cầu dừng…':stopping==='uncertain'?'Chưa xác định yêu cầu dừng đã đến Codex; kiểm tra phiên trước khi thử lại.':stopping==='accepted'?'Đã gửi yêu cầu dừng; đang chờ trạng thái phiên.':preparing?'Đang chuẩn bị ảnh…':loading?'Đang tải tệp lên máy tính…':sending?.state==='uncertain'?'Chưa xác định tin đã được gửi chưa; kiểm tra hội thoại trước khi gửi lại.':sending?'Đang gửi…':pending?'Đang chờ bạn trả lời':external?'Sẵn sàng nhận tin nhắn':t?.status==='idle'?'':statusLabels[status]||''));setHidden(composer,!enabled);input.placeholder=external&&route.transport==='desktop'?'Nhắn vào chat Codex Desktop này…':'Nhắn cho Codex…';renderOutbox();renderActivity(t,sending,pending);renderParentComposer(route);renderPrimaryAction();}
 function renderPrimaryAction(){
  const thread=snapshot.threads.find(t=>t.id===selected),route=externalRoutes.get(selected),status=thread?.status||observedThreadStates.get(selected),parent=route?.transport==='desktop-agent-parent';
  const content=!!input.value.trim()||selectedImages.length>0||selectedFiles.length>0,draft=content||quoteDrafts.has(selected),canSend=!!thread||!thread&&route?.can_send===true;
  const blocking=snapshot.pending.some(r=>r.thread_id===selected&&r.transport!=='desktop-question'),locked=!authenticated||!opened||!selected||blocking||pendingSends.has(selected)||uploading.has(selected)||preparingImages.has(selected)||nativeCommandPending;
  const canStop=!parent&&status==='running'&&(!!thread&&!thread.external||route?.can_interrupt===true),resume=nativeControls?.resumeState?.(),canResume=!parent&&status!=='running'&&resume?.available===true;
  const action=!draft&&canStop?'stop':!draft&&canResume?'continue':'send',label=action==='stop'?'Dừng lượt':action==='continue'?'Tiếp tục':parent?'Gửi qua chat cha':'Gửi tin nhắn';
  const disabled=locked||(action==='stop'?pendingInterrupts.has(selected):action==='continue'?snapshot.pending.some(r=>r.thread_id===selected):!content||!canSend||selectedFiles.some(file=>file.state!=='ready'));
  setDisabled(send,disabled);if(send.dataset.action!==action){send.dataset.action=action;send.innerHTML=action==='stop'?'<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="6" width="12" height="12" rx="2"/></svg>':action==='continue'?'<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M8 5v14l11-7Z"/></svg>':'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 19V5m-6 6 6-6 6 6"/></svg>';}
  if(send.getAttribute('aria-label')!==label)send.setAttribute('aria-label',label);if(send.title!==label)send.title=label;
 }
 send.onclick=event=>{renderPrimaryAction();if(send.dataset.action==='stop'){event.preventDefault();if(!send.disabled)void stopTurn();}else if(send.dataset.action==='continue'){event.preventDefault();if(send.disabled)return;const id=selected;nativeCommandPending=true;renderState();void nativeControls.resumeInterrupted().catch(error=>{if(id===selected)clientError=error.message;}).finally(()=>{nativeCommandPending=false;if(id===selected)renderState();});}};
 chatTools.addEventListener('cockdex-chat-controls-state',renderPrimaryAction);
 function renderParentComposer(route){
  const parent=route?.transport==='desktop-agent-parent',available=parent&&route.can_send;
  if(parent){setHidden(stop,true);setDisabled(stop,true);}
  setHidden(parentRouteNote,!available);
  if(available){const signature=String(route.parent_thread_id)+String(route.parent_title||'');if(parentRouteNote.dataset.route!==signature){parentRouteNote.dataset.route=signature;const link=parentChatLink(route.parent_thread_id,'Qua Cockdex');link.title='Qua chat '+String(route.parent_title||'Cockdex')+' · '+route.parent_thread_id;link.setAttribute('aria-label','Qua Cockdex · '+String(route.parent_title||'chat cha'));parentRouteNote.replaceChildren(link);}if(route.can_send_images!==true)setDisabled(attach,true);if(route.can_upload_files!==true)setDisabled(fileAttach,true);input.placeholder='Yêu cầu cho agent…';}
  const agentStatus=snapshot.threads.find(item=>item.id===selected)?.status||observedThreadStates.get(selected);
  if(agentStatus&&agentStatus!=='running'&&parentStopRequests.get(selected)?.state==='routed')parentStopRequests.delete(selected);
  const fileTitle=parent?(route.can_upload_files===true?'Tệp được gửi tới chat cha để chuyển cho agent':'Chat cha chưa sẵn sàng nhận tệp'):'Đính kèm tệp';if(fileAttach.title!==fileTitle)fileAttach.title=fileTitle;
  const imageTitle=parent?(route.can_send_images===true?'Ảnh được gửi tới chat cha để chuyển cho agent':'Chat cha chưa sẵn sàng nhận ảnh'):'Đính kèm ảnh';if(attach.title!==imageTitle)attach.title=imageTitle;
  const label=parent?'Gửi qua chat cha':'Gửi tin nhắn';if(send.getAttribute('aria-label')!==label)send.setAttribute('aria-label',label);if(send.title!==(parent?'Gửi qua chat cha':''))send.title=parent?'Gửi qua chat cha':'';
 }



 function renderActivity(thread,sending,pending){
  const follow=timeline.scrollHeight-timeline.scrollTop-timeline.clientHeight<70;
  let state='',label='';
  if(sending){state=sending.state==='uncertain'?'uncertain':'sending';label=sending.state==='uncertain'?'Chưa xác định tin nhắn đã gửi.':'Đang gửi tin nhắn…';}
  else if(pending&&!timeline.querySelector('.control-request')){state='pending';label='Cần bạn trả lời';}
  else if(pending){activity.remove();return;}
  else if(['failed','blocked','cancelled'].includes(thread?.status)){state='error';label=statusLabels[thread.status];}
  else if(thread?.runtime_notice){const notice=thread.runtime_notice;state=notice.kind==='retry'?'retry':'error';label=state==='retry'?'Đang thử kết nối lại':'Không nhận được phản hồi';if(state==='retry'&&Number.isInteger(notice.attempt)&&Number.isInteger(notice.max_attempts))label+=' · '+notice.attempt+'/'+notice.max_attempts;}
  else if(thread?.status==='running'){const messages=thread.messages||[],lastUser=messages.findLastIndex(m=>m.role==='user'),recent=messages.slice(lastUser+1),tool=recent.findLast(m=>m.role==='tool'&&m.item?.status==='inProgress');state=tool?'tool':recent.some(m=>m.role==='assistant'&&m.text)?'streaming':'waiting';label=tool?'Đang thực hiện…':state==='streaming'?'Đang trả lời…':'Đang chờ phản hồi…';}
  if(!state){activity.remove();return;}
  if(activity.dataset.state!==state)activity.dataset.state=state;setText(activityText,label);
  const terminal=['failed','blocked','cancelled'].includes(thread?.status),notice=terminal?{message:thread.turn_error?.message||statusLabels[thread.status],details:thread.turn_error?.code||''}:thread?.runtime_notice,showNotice=!!notice&&['retry','error'].includes(state);if(terminal)activityDetails.open=true;setHidden(activityDetails,!showNotice);if(showNotice){setText(activityReason,notice.message||'Codex gặp lỗi');setText(activityExtra,notice.details||'');setHidden(activityExtra,!notice.details);}
  if(activity.parentNode!==timeline)timeline.insertBefore(activity,timeline.querySelector('.control-request'));
  if(follow&&timeline.scrollHeight-timeline.scrollTop-timeline.clientHeight>1)timeline.scrollTop=timeline.scrollHeight;
 }

 function responseProgress(root,message,busy=false){
  const status=root.querySelector('.control-request-status');
  if(status.dataset.message!==message||status.classList.contains('busy')!==busy){
   status.dataset.message=message;status.classList.toggle('busy',busy);
   const spinner=el('i',undefined,'spinner');spinner.setAttribute('aria-hidden','true');
   status.replaceChildren(...(busy?[spinner,el('span',message)]:message?[el('span',message)]:[]));
  }
  if(root.getAttribute('aria-busy')!==String(busy))root.setAttribute('aria-busy',String(busy));
 }
 function permissionDetails(host,key,value){
  if(key==='network'){host.append(el('p',value.enabled===true?'Cho phép kết nối mạng':value.enabled===false?'Không cho phép kết nối mạng':JSON.stringify(value)));return;}
  if(key==='fileSystem'||key==='file_system'){
   const paths=[];for(const access of ['read','write'])for(const path of value[access]||[])paths.push({access,path});
   for(const entry of value.entries||[])paths.push(entry);
   if(paths.length){const list=el('ul',undefined,'control-permission-paths');for(const entry of paths){const path=entry.path,shown=typeof path==='string'?path:path?.type==='path'?path.path:path?.type==='glob_pattern'?path.pattern:JSON.stringify(path);
    const row=el('li');row.append(el('span',({read:'Đọc',write:'Ghi',deny:'Chặn'})[entry.access]||entry.access),el('code',shown));list.append(row);}host.append(list);return;}
  }
  host.append(el('pre',JSON.stringify(value,null,2)));
 }
 function responseForm(request){const root=el('section',undefined,'control-request'),p=request.params||{},approval=p._meta?.codex_approval_kind==='mcp_tool_call',title=request.method==='item/tool/requestUserInput'?'Codex cần bạn trả lời':request.method==='mcpServer/elicitation/request'?(approval?'Yêu cầu chấp thuận':'Công cụ cần thông tin'):'Yêu cầu chấp thuận';root.dataset.request=request.key;root.setAttribute('aria-label',title);
  const heading=el('h3',undefined,'control-request-heading'),body=el('div',undefined,'control-request-body'),summary=p.message||p.reason||p.questions?.[0]?.question||p.command||title,preview=el('span',summary,'control-request-summary');
  body.id='request-'+(crypto.randomUUID?crypto.randomUUID():randomUUID());
  const toggle=button('',()=>setFolded(!body.hidden),'control-request-toggle');
  function setFolded(collapsed){body.hidden=collapsed;preview.hidden=!collapsed;toggle.setAttribute('aria-expanded',String(!collapsed));toggle.setAttribute('aria-label',collapsed?'Mở yêu cầu: '+summary:'Thu gọn yêu cầu');toggle.title=collapsed?'Mở yêu cầu':'Thu gọn yêu cầu';root.classList.toggle('collapsed',collapsed);}
  const chevron=el('span',undefined,'control-request-chevron');chevron.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 14 6-6 6 6"/></svg>';
  toggle.setAttribute('aria-controls',body.id);toggle.append(preview,chevron);setFolded(false);heading.append(toggle);root.append(heading);
  const error=el('div','','control-error'),status=el('div','','control-request-status');status.setAttribute('role','status');
  if(request.transport==='desktop-question'){
   root.classList.add('control-question');
   const content=el('div',undefined,'control-request-content');
   for(const question of p.questions||[])content.append(el('p',question.question||question.header));
   content.append(el('p','Trả lời trong Codex Desktop.'));
    body.append(content,status);root.append(body);
   return root;
  }
  let confirmation;
  async function respond(response){
   if(root._submitting||uncertainRequests.has(request.key))return;
    root._submitting=true;setText(error,'');for(const b of body.querySelectorAll('button'))setDisabled(b,true);
   responseProgress(root,'Đang gửi…',true);
   try{
    await act({action:'respond',thread_id:request.thread_id,request_key:request.key,response});
    if(!root.isConnected)return;
    responseProgress(root,'Đang chờ Codex xác nhận…',true);
    confirmation=setTimeout(()=>{
     if(root.isConnected&&!uncertainRequests.has(request.key)&&snapshot.pending.some(item=>item.key===request.key&&item.state!=='uncertain')){root._longWait=true;responseProgress(root,'Codex vẫn đang xử lý câu trả lời. Tiếp tục chờ xác nhận…',true);}
    },18000);
   }catch(e){
    setText(error,e.message);
    if(uncertain(e)){uncertainRequests.add(request.key);responseProgress(root,'Chưa xác định kết quả. Kiểm tra câu hỏi trước khi gửi lại.');}
     else{root._submitting=false;responseProgress(root,'');for(const b of body.querySelectorAll('button'))setDisabled(b,false);}
   }
  }
  root._finish=()=>clearTimeout(confirmation);
  const actions=el('div',undefined,'control-actions');
  if(request.method==='item/tool/requestUserInput'){
   root.classList.add('control-question');
   const questions=[];
   for(const q of p.questions||[]){
    const field=el('fieldset'),legend=el('legend',q.question||q.header);
    if(typeof q.header==='string'&&q.header.trim()&&q.header!==q.question)legend.prepend(el('small',q.header+' · '));
    const free=el(q.isSecret?'input':'textarea'),options=q.options||[];
    if(q.isSecret){free.type='password';free.autocomplete='off';}else free.rows=2;
    free.placeholder='Nhập câu trả lời…';free.setAttribute('aria-label',q.question||q.header||'Câu trả lời');
    field.append(legend);
    if(options.length){
     const list=el('div',undefined,'control-question-options');
     const allowOther=q.isOther===true||['desktop-async-relay','cockdex-human-input'].includes(request.transport);let other;
     free.hidden=true;
     for(const option of options){
      const label=el('label',undefined,'control-option'),radio=el('input'),copy=el('span',option.label);
      radio.type='radio';radio.name=request.key+'-'+q.id;radio.value=option.label;
      if(typeof option.label==='string'&&!option.label.trim())radio.setAttribute('aria-label','Lựa chọn không có nội dung hiển thị');
      if(option.description)copy.append(el('small',option.description));
      radio.onchange=()=>{free.value='';setHidden(free,true);if(other)setHidden(other,false);};
      label.append(radio,copy);list.append(label);
     }
     field.append(list);
     if(allowOther){other=button('Trả lời khác',()=>{for(const radio of list.querySelectorAll('input'))radio.checked=false;setHidden(other,true);setHidden(free,false);free.focus();},'control-question-other');field.append(other);}
    }
    field.append(free);root.append(field);questions.push({q,field,free});
   }
   actions.append(button('Bỏ qua',()=>respond({answers:{}}),'control-skip'));
   actions.append(button('Gửi câu trả lời',()=>{
    const answers=Object.create(null);
    for(const {q,field,free}of questions){
     const selected=field.querySelector('input:checked');
     const value=!free.hidden&&free.value.trim()?free.value:selected?.value;
      if(value===undefined){if(request.transport==='desktop-async-relay')continue;setText(error,'Cần trả lời đầy đủ các câu hỏi.');return;}
     answers[q.id]={answers:[value]};
    }
     if(!Object.keys(answers).length){setText(error,'Chọn hoặc nhập câu trả lời.');return;}respond({answers});
   },'control-primary'));
  }
  else if(request.method==='item/permissions/requestApproval'&&request.transport==='desktop-permission-hook'){
   if(p.reason)root.append(el('p',p.reason));
   for(const [key,value]of Object.entries(p.permissions||{})){
    if(value==null)continue;
    root.append(el('p',key==='network'?'Truy cập mạng':key==='file_system'?'Truy cập tệp':key));
     permissionDetails(root,key,value);
   }
   root.append(el('p','Phạm vi lượt hiện tại'));
   if(local)root.append(el('p','Chờ duyệt trên điện thoại đã ghép nối.'));
   else actions.append(button('Cho phép lượt này',()=>respond({decision:'accept'}),'control-primary'),button('Từ chối',()=>respond({decision:'decline'})));
   actions.append(button('Duyệt trên máy tính',()=>respond({decision:'defer'})));
  }
  else if(request.method==='item/permissions/requestApproval'){
   if(p.reason)root.append(el('p',p.reason));
   const permissions={};
   for(const [key,value]of Object.entries(p.permissions||{})){
    if(value==null)continue;
    const copy=el('div',undefined,'control-permission-category');
    copy.append(el('p',key==='network'?'Truy cập mạng':'Truy cập tệp'));permissionDetails(copy,key,value);
    root.append(copy);permissions[key]=value;
   }
   if(Object.keys(permissions).length)actions.append(button('Cho phép một lần',()=>respond({permissions,scope:'turn'}),'control-primary'),button('Cho phép trong phiên',()=>respond({permissions,scope:'session'})));
   actions.append(button('Từ chối',()=>respond({permissions:{},scope:'turn'})));
  }
  else if(request.method==='mcpServer/elicitation/request'){
   let allowElicitationDecision=true;
   if(typeof p.serverName==='string'&&p.serverName)root.append(el('p','Máy chủ yêu cầu: '+p.serverName,'control-elicitation-server'));
   root.append(el('p',p.message||''));
   if(p.mode==='url'){
    const exactURL=typeof p.url==='string'?p.url:'',protectedRequest=['attestation','verificationId','challenge'].some(key=>Object.hasOwn(p,key));
    let parsed;
    try{
     if(!/^https?:\/\//i.test(exactURL)||/[\s\u0000-\u0020\u007f-\u009f\\]/.test(exactURL))throw Error('unsafe');
     const authority=exactURL.slice(exactURL.indexOf('://')+3).split(/[/?#]/,1)[0];
     if(!authority||authority.includes('@')||authority.includes('%'))throw Error('unsafe');
     parsed=new URL(exactURL);if(!parsed.hostname||parsed.username||parsed.password||parsed.port&&(!/^\d+$/.test(parsed.port)||+parsed.port<1||+parsed.port>65535))throw Error('unsafe');
    }catch{parsed=null;}
    if(parsed)root.append(el('strong','Đích: '+parsed.hostname,'control-elicitation-domain'));
    root.append(el('pre',exactURL||'Liên kết không hợp lệ','control-elicitation-url'));
    const generic=!!parsed&&!protectedRequest&&typeof p.serverName==='string'&&!!p.serverName&&typeof p.elicitationId==='string'&&!!p.elicitationId&&typeof p.message==='string';
    const supported=request.transport!=='desktop-relay'||request.supports_url_elicitation===true;
    allowElicitationDecision=generic&&supported;
    if(!generic)root.append(el('p','Yêu cầu này cần xử lý tại ứng dụng gốc. Không mở liên kết hoặc gửi chấp thuận từ đây.'));
    else if(!supported)root.append(el('p','Relay đang chạy chưa hỗ trợ yêu cầu mở liên kết. Yêu cầu được giữ nguyên trong Codex Desktop.'));
    else{
     root.append(el('p','Bạn đồng ý mở liên kết bên ngoài. Việc đăng nhập hoặc xác thực diễn ra trong trình duyệt; chấp thuận không xác nhận đã hoàn tất.'));
     let opening=false,consented=false;
     const nativeOpen=window.pywebview?.api?.open_external_url;
     const open=nativeOpen?button('Mở trong trình duyệt',async()=>{
      if(opening||consented||root._submitting||uncertainRequests.has(request.key))return;
      opening=true;for(const button of body.querySelectorAll('button'))setDisabled(button,true);setText(error,'');responseProgress(root,'Đang mở trình duyệt…',true);
      try{const result=await window.pywebview.api.open_external_url(exactURL);if(result?.opened!==true)throw Error('Chưa mở được trình duyệt ngoài.');consented=true;if(root.isConnected)await respond({action:'accept'});}
      catch(problem){if(root.isConnected&&document?.documentElement){setText(error,problem.message||'Không mở được trình duyệt ngoài.');responseProgress(root,'');}}
      finally{opening=false;if(consented)setDisabled(open,true);else if(!root._submitting&&!uncertainRequests.has(request.key))for(const button of body.querySelectorAll('button'))setDisabled(button,false);}
     },'control-primary'):el('a','Mở trong trình duyệt','control-primary settings-download');
     if(!nativeOpen){
      open.setAttribute('href',/Android/i.test(navigator.userAgent)?'cockdex://external?url='+encodeURIComponent(exactURL):exactURL);
      if(!/Android/i.test(navigator.userAgent)){open.target='_blank';open.rel='noopener noreferrer';}
      open.onclick=event=>{
       event.stopPropagation();if(opening||consented||root._submitting||uncertainRequests.has(request.key)){event.preventDefault();return;}
       // Keep the trusted anchor's default action: Android needs its real gesture
       // for the native external-browser route; never navigate this WebView by JS.
       consented=true;open.setAttribute('aria-disabled','true');open.tabIndex=-1;respond({action:'accept'});
      };
     }
     open.classList.add('control-url-open');actions.append(open);
    }
   }
   else{
    const formats=new Set(['email','uri','date','date-time']);
    const daysInMonth=(year,month)=>[31,year%4===0&&(year%100!==0||year%400===0)?29:28,31,30,31,30,31,31,30,31,30,31][month-1]||0;
    const validDate=value=>{const match=/^(\d{4})-(\d{2})-(\d{2})$/.exec(value);return !!match&&+match[2]>=1&&+match[2]<=12&&+match[3]>=1&&+match[3]<=daysInMonth(+match[1],+match[2]);};
    const validDateTime=value=>{
     const match=/^(\d{4}-\d{2}-\d{2})[Tt](\d{2}):(\d{2}):(\d{2})(?:\.\d+)?([Zz]|[+-]\d{2}:\d{2})$/.exec(value);
     if(!match||!validDate(match[1])||+match[2]>23||+match[3]>59||+match[4]>60)return false;
     const offset=match[5],hours=offset.length===1?0:+offset.slice(1,3),minutes=offset.length===1?0:+offset.slice(4,6);
     if(hours>23||minutes>59)return false;if(+match[4]!==60)return true;
     const [year,month,day]=match[1].split('-').map(Number),utc=new Date(0);utc.setUTCFullYear(year,month-1,day);utc.setUTCHours(+match[2],+match[3],0,0);
     utc.setTime(utc.getTime()-(offset[0]==='-'?-1:1)*(hours*60+minutes)*60000);
     return utc.getUTCHours()===23&&utc.getUTCMinutes()===59&&utc.getUTCDate()===daysInMonth(utc.getUTCFullYear(),utc.getUTCMonth()+1);
    };
    const validUri=value=>{
     if(!/^[A-Za-z][A-Za-z0-9+.-]*:/.test(value)||/[^A-Za-z0-9._~:/?#\[\]@!$&'()*+,;=%-]/.test(value)||/%(?![A-Fa-f0-9]{2})/.test(value)||value.split('#').length>2)return false;
     const rest=value.slice(value.indexOf(':')+1),hash=rest.indexOf('#'),fragment=hash<0?'':rest.slice(hash+1),head=hash<0?rest:rest.slice(0,hash),question=head.indexOf('?'),query=question<0?'':head.slice(question+1),hierarchy=question<0?head:head.slice(0,question);
     if(!/^[A-Za-z0-9._~!$&'()*+,;=:@%/?-]*$/.test(query)||!/^[A-Za-z0-9._~!$&'()*+,;=:@%/?-]*$/.test(fragment))return false;
     const authority=hierarchy.startsWith('//')?hierarchy.slice(2).split('/',1)[0]:null,path=authority==null?hierarchy:hierarchy.slice(authority.length+2);
     if(!/^[A-Za-z0-9._~!$&'()*+,;=:@%/-]*$/.test(path))return false;
     if(authority==null)return true;
     const at=authority.lastIndexOf('@'),user=at<0?'':authority.slice(0,at),hostPort=authority.slice(at+1);
     if(!/^[A-Za-z0-9._~!$&'()*+,;=:%-]*$/.test(user))return false;
     if(hostPort.startsWith('[')){
      const match=/^\[([^\]]+)\](?::\d*)?$/.exec(hostPort);if(!match)return false;
      if(/^v[0-9A-Fa-f]+\.[A-Za-z0-9._~!$&'()*+,;=:-]+$/.test(match[1]))return true;
      try{return !!new URL('http://['+match[1]+']/').hostname;}catch{return false;}
     }
     return /^[A-Za-z0-9._~!$&'()*+,;=%-]*(?::\d*)?$/.test(hostPort);
    };
    const validEmail=value=>{
     value=value.replace(/\r\n(?=[ \t])/g,'');
     if(!value||/[^\x09\x20-\x7e]/.test(value))return false;
     let cleaned='',quoted=false,comment=0,escaped=false;
     for(const char of value){if(escaped){if(!comment)cleaned+='\\'+char;escaped=false;continue;}if(char==='\\'&&(quoted||comment)){escaped=true;continue;}if(!quoted&&char==='('){comment++;continue;}if(comment){if(char===')')comment--;continue;}if(char==='"')quoted=!quoted;cleaned+=char;}
     if(quoted||comment||escaped)return false;cleaned=cleaned.trim();const index=cleaned.lastIndexOf('@');if(index<1||index===cleaned.length-1)return false;
     const local=cleaned.slice(0,index).trim(),domain=cleaned.slice(index+1).trim(),atom="[A-Za-z0-9!#$%&'*+/=?^_`{|}~-]+";
     return (new RegExp('^'+atom+'(?:\\.'+atom+')*$').test(local)||/^"(?:[^"\\]|\\[\x20-\x7e])*"$/.test(local))&&(new RegExp('^'+atom+'(?:\\.'+atom+')*$').test(domain)||/^\[[^\[\]\\]+\]$/.test(domain));
    };
    const validFormat=(format,value)=>format==='date'?validDate(value):format==='date-time'?validDateTime(value):format==='uri'?validUri(value):format==='email'?validEmail(value):true;
    const choices=f=>{
     if(Array.isArray(f?.enum))return f.enum.map((value,index)=>({value,label:f.enumNames?.[index]??String(value)}));
     const options=f?.oneOf||f?.anyOf;
     return Array.isArray(options)&&options.length&&options.every(option=>option&&typeof option.const==='string')?options.map(option=>({value:option.const,label:option.title??option.const})):null;
    };
    const only=(value,keys)=>value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).every(key=>keys.includes(key));
    const baseKeys=['type','title','description','default'];
    const validBound=(value,integer=false)=>value==null||typeof value==='number'&&Number.isFinite(value)&&(!integer||Number.isInteger(value)&&value>=0);
    const enumShape=f=>!!choices(f)&&only(f,['type','enum','enumNames','oneOf','anyOf'])&&(f.type==null||f.type==='string')&&!(f.oneOf&&f.anyOf)&&(f.enumNames==null||Array.isArray(f.enumNames)&&f.enumNames.every(value=>typeof value==='string'))&&(!f.enum||f.enum.every(value=>typeof value==='string'))&&(!(f.oneOf||f.anyOf)||(f.oneOf||f.anyOf).every(option=>only(option,['const','title'])&&typeof option.const==='string'));
    const supportedField=f=>{
     if(!f||typeof f!=='object')return false;
     if(f.type==='array')return only(f,[...baseKeys,'items','minItems','maxItems'])&&validBound(f.minItems,true)&&validBound(f.maxItems,true)&&enumShape(f.items);
     if(f.type==='string')return only(f,[...baseKeys,'minLength','maxLength','format','enum','enumNames','oneOf','anyOf'])&&validBound(f.minLength,true)&&validBound(f.maxLength,true)&&(f.format==null||formats.has(f.format))&&(!(f.oneOf||f.anyOf)||enumShape({type:f.type,...(f.oneOf?{oneOf:f.oneOf}:{anyOf:f.anyOf})}))&&(!f.enum||Array.isArray(f.enum)&&f.enum.every(value=>typeof value==='string'));
     if(['integer','number'].includes(f.type))return only(f,[...baseKeys,'minimum','maximum'])&&validBound(f.minimum)&&validBound(f.maximum);
     return f.type==='boolean'&&only(f,baseKeys);
    };
    const typedShape=schema=>{const props=schema?.properties||{};return schema?.type==='object'&&only(schema,['type','properties','required','title','description','$schema','additionalProperties'])&&(schema.additionalProperties==null||schema.additionalProperties===false)&&only(props,Object.keys(props))&&Array.isArray(schema.required??[])&&(schema.required??[]).every(key=>typeof key==='string'&&Object.hasOwn(props,key))&&Object.values(props).every(supportedField);};
    const customMode=p.mode==='openai/form'||p.mode==='openaiForm',legacyTyped=customMode&&request.transport==='desktop-relay'&&request.supports_extended_forms!==true&&typedShape(p.requestedSchema);
    if(customMode&&!legacyTyped){
     const helper=window.CockdexFormFields?.create({schema:p.requestedSchema,validateFormat:validFormat});
     if(!helper)root.append(el('p','Chưa tải được biểu mẫu đầy đủ. Mở lại phiên để thử lại.'));
     else{
      root.append(helper.element);
      const helperUnsupported=request.transport==='desktop-relay'&&request.supports_extended_forms!==true;
      if(helperUnsupported){helper.setReadonly();root.append(el('p','Relay đang chạy chưa hỗ trợ biểu mẫu đầy đủ. Yêu cầu được giữ nguyên trong Codex Desktop.'));}
      const accept=persist=>{try{const content=helper.getValue();respond({action:'accept',content,...(persist?{_meta:{persist}}:{})});}catch(problem){setText(error,problem.message||'Kiểm tra các trường trong biểu mẫu.');}};
      if(!helperUnsupported&&!helper.blocked){actions.append(button(approval?'Cho phép một lần':'Gửi',()=>accept(),'control-primary'));
       if(approval&&request.supports_persistence!==false){const offered=Array.isArray(p._meta.persist)?p._meta.persist:[p._meta.persist];for(const [scope,label]of [['session','Cho phép trong phiên'],['always','Luôn cho phép']])if(offered.includes(scope))actions.append(button(label,()=>accept(scope)));}
      }
     }
    }else{
    const fields=[],schema=p.requestedSchema,props=schema?.properties||{},supported=typedShape(schema);
    if(!supported)root.append(el('p','Biểu mẫu này cần xử lý tại ứng dụng gốc.'));
    else{
     if(approval){
      if(p._meta.origin)root.append(el('p','Nguồn: '+p._meta.origin));
      const params=p._meta.tool_params_display;
      if(Array.isArray(params))for(const entry of params){root.append(el('p',entry.display_name||entry.name),el('pre',typeof entry.value==='string'?entry.value:JSON.stringify(entry.value,null,2)));}
      else if(p._meta.tool_params&&Object.keys(p._meta.tool_params).some(key=>key!=='origin'))root.append(el('pre',JSON.stringify(p._meta.tool_params,null,2)));
     }
     for(const[key,fieldSchema]of Object.entries(props)){
      const multi=fieldSchema.type==='array',options=choices(multi?fieldSchema.items:fieldSchema),choice=!!options||fieldSchema.type==='boolean',label=el(multi?'fieldset':'label',multi?undefined:fieldSchema.title||key),input=multi?label:choice?el('select'):el('input');input.dataset.field=key;
      if(multi){label.append(el('legend',fieldSchema.title||key));for(const option of options){const row=el('label'),check=el('input');check.type='checkbox';check.value=JSON.stringify(option.value);row.append(check,el('span',option.label));label.append(row);}const limits=[];if(fieldSchema.minItems!=null)limits.push('ít nhất '+fieldSchema.minItems);if(fieldSchema.maxItems!=null)limits.push('tối đa '+fieldSchema.maxItems);if(limits.length)label.append(el('small','Chọn '+limits.join(', ')));}
      else if(choice){const empty=el('option','Chọn…');empty.value='';input.append(empty);for(const option of options||[{value:true,label:'Có'},{value:false,label:'Không'}]){const o=el('option',option.label);o.value=JSON.stringify(option.value);input.append(o);}}
      else{input.type=['integer','number'].includes(fieldSchema.type)?'number':'text';if(input.type==='number'){input.step=fieldSchema.type==='integer'?'1':'any';if(fieldSchema.minimum!=null)input.min=fieldSchema.minimum;if(fieldSchema.maximum!=null)input.max=fieldSchema.maximum;}else{
       if(fieldSchema.format==='email'){input.inputMode='email';input.autocapitalize='off';}
       if(fieldSchema.format==='uri'){input.inputMode='url';input.autocapitalize='off';}
       if(fieldSchema.format==='date')input.placeholder='YYYY-MM-DD';
       if(fieldSchema.format==='date-time'){input.placeholder='2026-12-12T10:00:00+07:00';label.append(el('small','Gồm múi giờ Z hoặc ±HH:MM; giữ nguyên giá trị bạn nhập.'));}
      }}
      if(Object.prototype.hasOwnProperty.call(fieldSchema,'default')){
       const initial=fieldSchema.default;
       if(multi&&Array.isArray(initial)){for(const check of input.querySelectorAll('input'))check.checked=initial.some(value=>JSON.stringify(value)===check.value);}
       else if(choice){const value=JSON.stringify(initial);if([...input.options].some(option=>option.value===value))input.value=value;}
       else if((typeof initial==='string'&&fieldSchema.type==='string')||(typeof initial==='number'&&Number.isFinite(initial)&&['integer','number'].includes(fieldSchema.type)))input.value=String(initial);
      }
      if(fieldSchema.description)label.append(el('small',fieldSchema.description));if(!multi)label.append(input);root.append(label);
      let empty;
      if(!schema.required?.includes(key)&&(multi||fieldSchema.type==='string'&&!choice)){
       const emptyLabel=el('label',undefined,'control-option'),caption=el('span','Gửi giá trị rỗng');empty=el('input');empty.type='checkbox';empty.setAttribute('aria-label','Gửi giá trị rỗng cho '+(fieldSchema.title||key));
       empty.checked=fieldSchema.default===''||Array.isArray(fieldSchema.default)&&fieldSchema.default.length===0;
       input.addEventListener(multi?'change':'input',()=>{empty.checked=true;});emptyLabel.append(empty,caption);root.append(emptyLabel);
      }
      input.setAttribute('aria-label',fieldSchema.title||key);input.setAttribute('aria-required',String(!!schema.required?.includes(key)));
      const displayDefault=input.value,originalDefault=fieldSchema.type==='string'&&!choice&&typeof fieldSchema.default==='string'?fieldSchema.default:undefined;let edited=false;
      input.addEventListener('input',()=>{edited=true;});
      fields.push({key,schema:fieldSchema,input,choice,multi,empty,value:()=>!edited&&originalDefault!==undefined&&input.value===displayDefault?originalDefault:input.value});
     }
     const helperUnsupported=request.transport==='desktop-relay'&&!request.supports_titled_multi_select&&fields.some(f=>f.multi&&f.schema.items?.anyOf&&!f.schema.items.type);
     if(helperUnsupported)root.append(el('p','Relay đang chạy chưa hỗ trợ biểu mẫu chọn nhiều có nhãn. Câu hỏi được giữ nguyên trong Codex Desktop.'));
     const accept=persist=>{const content={},invalid=(f,message)=>{f.input.setAttribute('aria-invalid','true');setText(error,(f.schema.title||f.key)+': '+message);(f.multi?f.input.querySelector('input'):f.input)?.focus();};
      for(const f of fields){f.input.removeAttribute('aria-invalid');const required=schema.required?.includes(f.key);if(f.multi){const selected=[...f.input.querySelectorAll('input:checked')].map(input=>JSON.parse(input.value));if(!selected.length&&!required&&!f.empty?.checked)continue;if(selected.length<(f.schema.minItems??0)||selected.length>(f.schema.maxItems??100)){invalid(f,'Số lựa chọn chưa đúng giới hạn của câu hỏi.');return;}content[f.key]=selected;continue;}
      const entered=f.value();if(!f.input.checkValidity()){invalid(f,'Giá trị chưa đúng giới hạn của câu hỏi.');return;}
      if(entered===''){if(f.schema.type==='string'&&!f.choice){if(!required&&!f.empty?.checked)continue;}else{if(required){invalid(f,'Cần trả lời trường bắt buộc.');return;}continue;}}
      const value=f.choice?JSON.parse(entered):['integer','number'].includes(f.schema.type)?Number(entered):entered;
      if(typeof value==='string'&&(Array.from(value).length<(f.schema.minLength??0)||Array.from(value).length>(f.schema.maxLength??32000)||!validFormat(f.schema.format,value))){invalid(f,f.schema.format?'Giá trị chưa đúng định dạng '+f.schema.format+'.':'Độ dài chưa đúng giới hạn của câu hỏi.');return;}
      if(typeof value==='number'&&(!Number.isFinite(value)||f.schema.type==='integer'&&!Number.isInteger(value))){invalid(f,'Trường số không hợp lệ.');return;}content[f.key]=value;}
      respond({action:'accept',content,...(persist?{_meta:{persist}}:{})});};
     if(!helperUnsupported)actions.append(button(approval?'Cho phép một lần':'Gửi',()=>accept(),'control-primary'));
     if(!helperUnsupported&&approval&&request.supports_persistence!==false){const offered=Array.isArray(p._meta.persist)?p._meta.persist:[p._meta.persist];
      for(const [scope,label]of [['session','Cho phép trong phiên'],['always','Luôn cho phép']])if(offered.includes(scope))actions.append(button(label,()=>accept(scope)));
     }
    }
    }
   }
   if(allowElicitationDecision)actions.append(button('Từ chối',()=>respond({action:'decline'})),button('Hủy',()=>respond({action:'cancel'})));
  }
  else{
   if(p.reason)root.append(el('p',p.reason));
   if(p.cwd)root.append(el('p',p.cwd));
   if(p.command)root.append(el('pre',p.command));
   if(request.item?.changes)root.append(el('pre',JSON.stringify(request.item.changes,null,2)));
   if(p.grantRoot)root.append(el('p','Phạm vi ghi: '+p.grantRoot));
   if(p.networkApprovalContext)root.append(el('pre',JSON.stringify(p.networkApprovalContext,null,2)));
   const hook=request.transport==='desktop-permission-hook',file=request.method==='item/fileChange/requestApproval';
   if(hook&&local)root.append(el('p','Chờ duyệt trên điện thoại đã ghép nối.'));
   else{
     if(!file||request.item?.changes){
      const offered=p.availableDecisions,can=decision=>!Array.isArray(offered)||offered.some(value=>JSON.stringify(value)===JSON.stringify(decision));
      if(can('accept'))actions.append(button('Chấp thuận lần này',()=>respond({decision:'accept'}),'control-primary'));
      if(!hook&&request.supports_extended_approvals!==false){
       if(can('acceptForSession'))actions.append(button('Chấp thuận trong phiên',()=>respond({decision:'acceptForSession'})));
       if(!file&&Array.isArray(p.proposedExecpolicyAmendment)&&p.proposedExecpolicyAmendment.length){const decision={acceptWithExecpolicyAmendment:{execpolicy_amendment:p.proposedExecpolicyAmendment}};
        if(can(decision)){root.append(el('p','Quy tắc được đề xuất'),el('pre',JSON.stringify(p.proposedExecpolicyAmendment)));actions.append(button('Luôn cho phép lệnh tương tự',()=>respond({decision})));}}
       if(!file)for(const proposal of p.proposedNetworkPolicyAmendments||[]){const decision={applyNetworkPolicyAmendment:{network_policy_amendment:proposal}};if(can(decision)){root.append(el('pre',JSON.stringify(proposal,null,2)));actions.append(button((proposal.action==='deny'?'Luôn chặn ':'Luôn cho phép ')+(proposal.host||'kết nối này'),()=>respond({decision})));}}
      }
     }
    else root.append(el('p','Chưa có chi tiết thay đổi tệp để duyệt.'));
    if(hook||!Array.isArray(p.availableDecisions)||p.availableDecisions.includes('decline'))actions.append(button('Từ chối',()=>respond({decision:'decline'})));
   }
   if(hook)actions.append(button('Duyệt trên máy tính',()=>respond({decision:'defer'})));
   else if(!Array.isArray(p.availableDecisions)||p.availableDecisions.includes('cancel'))actions.append(button('Huỷ lượt',()=>respond({decision:'cancel'})));
  }
  const content=el('div',undefined,'control-request-content');
  content.append(...[...root.children].slice(1));body.append(content,actions,status,error);root.append(body);return root;
 }
 function renderRequests(){
  const ids=new Set();
  for(const request of snapshot.pending.filter(item=>item.thread_id===selected)){
   ids.add(request.key);
   let root=requestNodes.get(request.key);
   const shape=JSON.stringify([request.transport,request.method,request.params,request.item,request.supports_persistence,request.supports_extended_approvals]);
   if(root&&root._shape!==shape){root._finish?.();root.remove();root=null;}
   if(!root){root=responseForm(request);root._shape=shape;requestNodes.set(request.key,root);timeline.append(root);}
   const transmitting=request.state!=='pending';
   root.classList.toggle('sending',transmitting);
   if(transmitting){
     for(const button of root.querySelectorAll('.control-request-body button'))setDisabled(button,true);
    if(request.state==='uncertain')responseProgress(root,'Chưa xác định kết quả · không gửi lại tự động. Kiểm tra trạng thái trong Codex.');
    else if(root._longWait)responseProgress(root,'Codex vẫn đang xử lý câu trả lời. Tiếp tục chờ xác nhận…',true);
    else if(!root._submitting)responseProgress(root,'Đang chờ Codex xác nhận…',true);
   }
   if(requestTarget===request.key){root.scrollIntoView?.({block:'nearest',behavior:'auto'});requestTarget='';}
  }
  for(const [id,root]of requestNodes)if(!ids.has(id)){
   root._finish?.();
   if(root.animate&&!matchMedia('(prefers-reduced-motion: reduce)').matches)root.animate([{opacity:1},{opacity:0}],{duration:130}).finished.finally(()=>root.remove());
   else root.remove();
   requestNodes.delete(id);
  }
  timeline.classList.toggle('has-control-requests',ids.size>0);
  syncTranscriptHost();
 }
 function badgeCards(){if(window.chatShell)return;for(const card of document.querySelectorAll('.card[data-session]')){const pending=snapshot.pending.filter(r=>r.thread_id===card.dataset.session);let b=card.querySelector('.control-pending');if(!pending.length){b?.remove();continue;}if(!b){b=button('Cần trả lời',e=>{e.stopPropagation();const id=card.dataset.session;if(window.chatShell)window.chatShell.choose(id);else open(id);},'control-pending');(card.querySelector('.card-project')||card.querySelector('.card-title')||card).append(b);}}}
 async function poll(){clearTimeout(timer);if(busy){queued=true;return;}if(document.hidden||!authenticated){timer=setTimeout(poll,5000);return;}busy=true;queued=false;const selection=selected,epoch=pollEpoch,controller=new AbortController();statePollController=controller;try{const data=await request('state?summary='+(opened?'0':'1')+'&thread_id='+encodeURIComponent(selection)+'&version='+version,undefined,controller);if(selection!==selected||epoch!==pollEpoch){queued=true;return;}const pendingPairs=data.pair_pending||0;if(pairCount!==pendingPairs){pairCount=pendingPairs;window.dispatchEvent(new CustomEvent('monitor-pair-count',{detail:pairCount}));}if(!data.unchanged){snapshot=data;version=data.version;const observed=snapshot.threads.find(t=>t.id===selected);if(observed&&observedThreadStates.get(selected)!==observed.status)observeThreadState(selected,observed.status);window.dispatchEvent(new CustomEvent('monitor-control-state',{detail:data}));const n=data.pending?.length||0;setText(count,n?String(n):'');const label=n?'Điều khiển · '+n+' yêu cầu chờ':'Điều khiển';if(launch.getAttribute('aria-label')!==label)launch.setAttribute('aria-label',label);if(opened)render();badgeCards();}presentPair(data);}catch(e){if(e.name==='AbortError'&&(selection!==selected||epoch!==pollEpoch)){queued=true;}else if(e.status===401){clearSession();if(opened)showLogin();}else if(opened)setText(stateLine,e.message);}finally{if(statePollController===controller)statePollController=null;busy=false;timer=setTimeout(poll,queued?0:opened?1000:5000);}}

 overlay.onclick=e=>{if(e.target===overlay)close();};
 document.addEventListener('keydown',e=>{if(!opened||presentation==='inline'||chatTools.querySelector('.cc-dialog[open]'))return;if(e.key==='Escape'){e.preventDefault();e.stopImmediatePropagation();close();}else if(e.key==='Tab'){const items=[...dialog.querySelectorAll('button:not(:disabled),input:not(:disabled),textarea:not(:disabled),select:not(:disabled),a[href]')].filter(n=>!n.closest('[hidden]')),first=items[0],last=items.at(-1);if(e.shiftKey&&document.activeElement===first){e.preventDefault();last?.focus();}else if(!e.shiftKey&&document.activeElement===last){e.preventDefault();first?.focus();}}},true);
 function hash(){const p=new URLSearchParams(location.hash.slice(1));const id=p.get('control');if(id&&/^[0-9a-f-]{36}$/.test(id)){if(document.getElementById('controlled-detail')){requestTarget=p.get('request')||'';window.chatShell?.choose(id);}else open(id,p.get('request')||'');}}window.addEventListener('hashchange',hash);document.addEventListener('visibilitychange',()=>{if(!document.hidden)poll();});
 window.monitorControl={quoteSelection,open,embed,closeModal:()=>{if(!opened||presentation!=='modal'||overlay.hidden)return false;close();return true;},syncTranscriptHost,observeMessages,observeThreadState,owns:id=>snapshot.threads.some(t=>t.id===id),getState:()=>snapshot,connectionStatus:()=>request('status'),unpair:async()=>{await request('unpair',{});clearSession();},petSettings:patch=>sessionRequest('pet',patch),desktopSettings:patch=>sessionRequest('desktop',patch),watchdogSettings:patch=>sessionRequest('watchdog',patch),notificationSettings:patch=>sessionRequest('notification-preferences',patch),markRead:(thread_id,revision)=>sessionRequest('pet/read',{thread_id,revision}),newChat:()=>{modalIntent='create';open();},pairPhone,requestCount:id=>snapshot.pending.filter(r=>r.thread_id===id).length};initialize();hash();
 Object.assign(window.monitorControl,{agentStopState,requestAgentStop:requestParentStop,showSearchContext,clearSearchContext,isAuthenticated:()=>authenticated});
})();
