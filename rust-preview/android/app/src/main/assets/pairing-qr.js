/* Offline native QR hook. Loaded from APK assets; no external scripts or fetches. */
(() => {
 'use strict';
 function privateAddress(value) {
  if(value==='auto')return true;
  const match=/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3}):(\d{1,5})$/.exec(value);
  if(!match)return false;
  const octets=match.slice(1,5).map(Number),port=Number(match[5]);
  return octets.every(n=>n>=0&&n<=255)&&port>0&&port<=65535&&
    (octets[0]===10||octets[0]===172&&octets[1]>=16&&octets[1]<=31||octets[0]===192&&octets[1]===168);
 }
 function parse(text) {
  if(typeof text!=='string'||text.length>4096||!text.startsWith('claudex-pair:1:'))throw new Error();
  const data=text.slice('claudex-pair:1:'.length);
  if(!/^[A-Za-z0-9_-]+$/.test(data))throw new Error();
  const raw=atob(data.replace(/-/g,'+').replace(/_/g,'/').padEnd(Math.ceil(data.length/4)*4,'='));
  const value=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(Uint8Array.from(raw,c=>c.charCodeAt(0))));
  if(!value||value.v!==1||value.app!=='claudex'||typeof value.code!=='string'||!/^[A-Za-z0-9_-]{64}$/.test(value.code)||
     typeof value.address!=='string'||!privateAddress(value.address))throw new Error();
  return value;
 }
 function message(text) {const hint=document.getElementById('hint');if(hint)hint.textContent=text;}
 function scanned(payload) {
  try {
   const value=parse(payload);
   if(typeof window.pair==='function')window.pair();
   const address=document.getElementById('addr'),key=document.getElementById('key');
   if(!address||!key)throw new Error();
   address.value=value.address;key.value=value.code;
   address.dispatchEvent(new Event('input',{bubbles:true}));key.dispatchEvent(new Event('input',{bubbles:true}));
   message('Đã quét mã PC. Kiểm tra địa chỉ rồi nhấn Kết nối để xác nhận ghép nối.');
  } catch (_) {message('Mã QR không phải mã ghép nối Claudex hợp lệ. Chưa thay đổi kết nối.');}
 }
 function install() {
  const setup=document.getElementById('setup');
  if(!setup||document.getElementById('scan-pairing-qr')||!window.Claudex||typeof Claudex.scanPairing!=='function')return;
  const button=document.createElement('button');button.id='scan-pairing-qr';button.type='button';button.setAttribute('aria-label','Quét mã QR trên PC');
  button.innerHTML='<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h3v3h-3zM21 14v3M14 21h3M21 21h-1"/></svg>Quét QR';
  button.onclick=()=>{try{Claudex.scanPairing();}catch(_){message('Chưa mở được camera. Bạn vẫn có thể nhập mã ghép nối.');}};
  setup.querySelector('.pairOptions').prepend(button);
 }
 window.ClaudexQr=Object.freeze({scanned,install});
 if(document.readyState==='loading')document.addEventListener('DOMContentLoaded',install,{once:true});else install();
})();
