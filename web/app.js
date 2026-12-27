"use strict";
const $=id=>document.getElementById(id);
let user=null, offset=0,total=0,active=null,playing=false,saveTimer=null,transcoded=false,transcodeStart=0,capabilities=null;
let libraries=[],collectionIds=[],queue=[],queuePosition=-1;
const limit=24;
const status=msg=>{$("status").textContent=msg;};
async function api(path, options={}){
  const response=await fetch(path,{...options,credentials:"same-origin",headers:{"Content-Type":"application/json",...options.headers}});
  if(!response.ok){let message="Request failed: "+response.status;try{message=(await response.json()).error||message;}catch{}throw Error(message);}
  if(response.status===204||response.status===201)return null;
  return response.json();
}
const run=fn=>async(...args)=>{try{await fn(...args);}catch(e){status(e.message);}};
function makeButton(text,fn){const b=document.createElement("button");b.textContent=text;b.type="button";b.onclick=run(fn);return b;}
function stopPlayer(){playing=false;active=null;transcoded=false;transcodeStart=0;if(saveTimer)clearInterval(saveTimer);saveTimer=null;const v=$("video");v.pause();v.removeAttribute("src");v.load();$("photo").removeAttribute("src");$("photo").hidden=true;$("player-card").hidden=true;}
function loggedOut(){user=null;libraries=[];collectionIds=[];queue=[];queuePosition=-1;capabilities=null;stopPlayer();$("dashboard").hidden=true;$("login").hidden=false;}
async function showDashboard(profile){user=profile;$("identity").textContent=profile.username+(profile.admin?" · Administrator":" · Viewer");$("scan").hidden=!profile.admin;$("admin-panel").hidden=!profile.admin;$("login").hidden=true;$("dashboard").hidden=false;offset=0;
  capabilities=await api("/api/transcode/capabilities").catch(()=>null);
  await loadLibraries();await loadLibrary();await loadCollections();if(profile.admin)await loadAccounts();}
async function loadLibraries(){
  libraries=await api("/api/libraries");const select=$("library-filter");select.replaceChildren(new Option("All libraries",""));for(const lib of libraries)select.append(new Option(lib.name+" · "+lib.kind,lib.id));
  $("library-info").textContent=libraries.map(x=>x.id+": "+x.name+" ("+x.kind+")").join(" • ");
}
function query(){return new URLSearchParams({limit:String(limit),offset:String(offset),q:$("search").value,view:$("view").value,...($("library-filter").value?{library:$("library-filter").value}:{})});}
async function loadLibrary(){
  const data=await api("/api/media?"+query());total=data.total;$("media").replaceChildren();
  status(total?total+" media items":"No matching media. An administrator can scan configured libraries.");
  for(const item of data.items){
    const card=document.createElement("article");card.className="item";const title=document.createElement("h3");title.textContent=item.title;
    const info=document.createElement("small");info.textContent=[item.metadata?.year,item.metadata?.artist,item.metadata?.genre,item.content_type,(item.size/1048576).toFixed(1)+" MB"].filter(Boolean).join(" · ");
    const btn=makeButton(item.content_type.startsWith("image/")?"View":"Play",()=>play(item));card.append(title,info,btn);
    const favorite=makeButton(item.favorite?"♥ Favorite":"♡ Favorite",async()=>{await api("/api/media/"+item.id+"/favorite",{method:"PUT",body:JSON.stringify({favorite:!item.favorite})});await loadLibrary();});
    card.append(makeButton("Technical info",async()=>{const info=await api("/api/media/"+item.id+"/probe");$("technical-info").textContent=JSON.stringify(info,null,2);$("technical-dialog").showModal();}),favorite,makeButton("Add to collection",()=>{if(!collectionIds.some(x=>x.id===item.id))collectionIds.push(item);showSelection();}));
    if(user.admin)card.append(makeButton("Edit metadata",()=>editMetadata(item)));
    $("media").append(card);
  }
  $("page").textContent=total?((offset+1)+"–"+Math.min(offset+limit,total)+" of "+total):"0 items";$("prev").disabled=offset===0;$("next").disabled=offset+limit>=total;
}
async function editMetadata(item){
  const dlg=$("metadata-dialog"),form=$("metadata-form");$("metadata-heading").textContent="Edit "+item.title;
  const fields=["title","year","genre","summary","rating","series","season","episode","artist","album"];
  for(const key of fields)form.elements[key].value=item.metadata?.[key]??(key==="title"?item.title:"");
  form.onsubmit=run(async e=>{e.preventDefault();const payload={};for(const k of fields){const value=form.elements[k].value.trim();payload[k]=value?(["year","season","episode"].includes(k)?Number(value):value):null;}
    await api("/api/media/"+item.id+"/metadata",{method:"PUT",body:JSON.stringify(payload)});dlg.close();await loadLibrary();});dlg.showModal();
}
async function loadAccounts(){
  const diag=await api("/api/admin/diagnostics");$("diagnostics").textContent=diag.media_count+" media · "+diag.library_count+" libraries · "+diag.account_count+" accounts · "+diag.active_sessions+" active sessions";
  const accounts=await api("/api/admin/users");$("accounts").replaceChildren();
  for(const account of accounts){const row=document.createElement("div");row.className="account";const title=document.createElement("strong");title.textContent=account.username+(account.admin?" (admin)":"");row.append(title);
    if(!account.admin){const label=document.createElement("label"),restricted=document.createElement("input");restricted.type="checkbox";restricted.checked=account.restricted;label.append(restricted," Restrict to selected libraries");row.append(label);
      const choices=libraries.map(lib=>{const label=document.createElement("label"),cb=document.createElement("input");cb.type="checkbox";cb.value=lib.id;cb.checked=account.libraries.includes(lib.id);label.append(cb," "+lib.name);row.append(label);return cb;});
      row.append(makeButton("Save access",async()=>{await api("/api/admin/users/"+account.id+"/access",{method:"PUT",body:JSON.stringify({restricted:restricted.checked,libraries:choices.filter(c=>c.checked).map(c=>Number(c.value))})});status("Permissions saved.");await loadAccounts();}));
    }
    row.append(makeButton("Revoke sessions",async()=>{if(!confirm("Sign this account out of all sessions?"))return;await api("/api/admin/users/"+account.id+"/revoke",{method:"POST"});if(account.id===user.id)loggedOut();else status("Sessions revoked.");}));$("accounts").append(row);
  }
}
function showSelection(){$("collection-count").textContent=collectionIds.length+" selected"+(collectionIds.length?": "+collectionIds.map(x=>x.title||x.id).join(", "):"");}
async function loadCollections(){
  const rows=await api("/api/collections");$("collection-list").replaceChildren();
  for(const c of rows){const row=document.createElement("div"),name=document.createElement("strong");name.textContent=c.name+" · "+c.media_ids.length+" items";row.className="account";row.append(name,makeButton("Play collection",async()=>{
    // Fetch individually via authenticated lookup so browsing pagination never hides a queue item.
    queue=[];for(const id of c.media_ids){const item=await api("/api/media/"+id).catch(()=>null);if(item)queue.push(item);}
    queuePosition=0;if(queue.length)await play(queue[0],true);else status("No accessible items in this collection.");
  }),makeButton("Edit selection",()=>{$("collection-name").value=c.name;collectionIds=c.media_ids.map(id=>({id}));showSelection();}),makeButton("Delete",async()=>{if(confirm("Remove this collection? Your media files stay untouched.")){await api("/api/collections/"+c.id,{method:"DELETE"});await loadCollections();}}));$("collection-list").append(row);}
}
async function saveProgress(){if(!active||!user||!playing||active.content_type.startsWith("image/"))return;const v=$("video");if(!Number.isFinite(v.currentTime)||!v.src)return;
  const duration=Number.isFinite(v.duration)?Math.max(0,Math.round(v.duration*1000)+transcodeStart):null;
  const pos=Math.max(0,Math.round(v.currentTime*1000)+transcodeStart);await api("/api/media/"+active.id+"/progress",{method:"PUT",body:JSON.stringify({position_ms:duration===null?pos:Math.min(pos,duration),duration_ms:duration,completed:v.ended&&!transcoded})});}
async function play(item,fromQueue=false,convert=false){await saveProgress().catch(()=>{});const v=$("video");playing=false;v.pause();active=item;transcoded=convert;transcodeStart=0;
  if(!fromQueue){queue=[];queuePosition=-1;}
  const progress=await api("/api/media/"+item.id+"/progress");if(active!==item)return;
  $("playing-title").textContent=item.title;$("player-card").hidden=false;
  const image=item.content_type.startsWith("image/");$("photo").hidden=!image;v.hidden=image;$("next-track").hidden=queuePosition<0||queuePosition>=queue.length-1;
  $("transcode").hidden=image||!capabilities?.configured||convert;
  if(image){v.removeAttribute("src");v.load();$("photo").src="/api/media/"+item.id+"/stream";$("playback-mode").textContent="Original photo";return;}
  $("photo").removeAttribute("src");if(convert&&progress.position_ms&&!progress.completed)transcodeStart=progress.position_ms;
  $("playback-mode").textContent=convert?"Converted H.264/AAC stream · seeking limited; start at saved position":"Direct playback · original file";
  v.src="/api/media/"+item.id+(convert?"/transcode?start_ms="+transcodeStart:"/stream");
  v.onloadedmetadata=()=>{if(active===item){if(!convert&&progress.position_ms&&!progress.completed&&Number.isFinite(v.duration))v.currentTime=Math.min(progress.position_ms/1000,v.duration);playing=true;}};
  v.load();if(saveTimer)clearInterval(saveTimer);saveTimer=setInterval(()=>saveProgress().catch(()=>{}),10000);
}
async function nextTrack(){if(queuePosition>=0&&queuePosition+1<queue.length){queuePosition++;await play(queue[queuePosition],true);}}
$("video").addEventListener("pause",()=>saveProgress().catch(()=>{}));
$("video").addEventListener("ended",()=>saveProgress().then(nextTrack).catch(()=>{}));
$("video").addEventListener("error",()=>{if(active&&!active.content_type.startsWith("image/"))status(transcoded?"Conversion could not play. Check the configured FFmpeg build and server.":capabilities?.configured?"Direct playback failed. Try Convert for browser.":"Direct playback failed. Configure FFmpeg for conversion.");});
$("transcode").onclick=run(()=>active&&play(active,queuePosition>=0,true));
$("next-track").onclick=run(nextTrack);
$("login-form").addEventListener("submit",async event=>{event.preventDefault();$("login-status").textContent="Signing in…";const password=$("password").value;$("password").value="";
  try{const result=await api("/api/auth/login",{method:"POST",body:JSON.stringify({username:$("username").value,password})});$("login-status").textContent="";await showDashboard(result.user);}catch(e){$("login-status").textContent=e.message;}});
$("scan").onclick=run(async()=>{if(!user?.admin)return;$("scan").disabled=true;status("Scanning local media…");try{await api("/api/admin/scan",{method:"POST"});offset=0;await loadLibrary();}finally{$("scan").disabled=false;}});
$("refresh").onclick=run(loadLibrary);$("prev").onclick=()=>{offset=Math.max(0,offset-limit);$("refresh").click();};$("next").onclick=()=>{if(offset+limit<total){offset+=limit;$("refresh").click();}};
$("search-btn").onclick=run(async()=>{offset=0;await loadLibrary();});for(const id of ["library-filter","view"])$(id).onchange=$("search-btn").onclick;
$("search").onkeydown=e=>{if(e.key==="Enter")$("search-btn").click();};
$("create-account").onsubmit=run(async e=>{e.preventDefault();const password=$("new-password").value;$("new-password").value="";await api("/api/admin/users",{method:"POST",body:JSON.stringify({username:$("new-username").value,password,admin:$("new-admin").checked})});e.target.reset();await loadAccounts();status("Local account created.");});
$("change-password").onsubmit=run(async e=>{e.preventDefault();const payload={current_password:$("old-password").value,new_password:$("change-new-password").value};e.target.reset();await api("/api/auth/password",{method:"POST",body:JSON.stringify(payload)});loggedOut();$("login-status").textContent="Password changed. Sign in again.";});
$("collection-form").onsubmit=run(async e=>{e.preventDefault();await api("/api/collections",{method:"POST",body:JSON.stringify({name:$("collection-name").value,media_ids:collectionIds.map(x=>x.id)})});collectionIds=[];showSelection();await loadCollections();});
$("clear-collection").onclick=()=>{collectionIds=[];showSelection();};
$("technical-close").onclick=()=>$("technical-dialog").close();
$("metadata-cancel").onclick=()=>$("metadata-dialog").close();
$("logout").onclick=run(async()=>{await saveProgress().catch(()=>{});await api("/api/auth/logout",{method:"POST"});loggedOut();});
(async()=>{try{const h=await api("/api/health");$("health").textContent="ONLINE · v"+h.version;}catch{$("health").textContent="UNAVAILABLE";}try{await showDashboard(await api("/api/auth/me"));}catch{loggedOut();}})();
