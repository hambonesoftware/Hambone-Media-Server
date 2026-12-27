"use strict";
const $=id=>document.getElementById(id);
let user=null, offset=0,total=0,active=null,playing=false,saveTimer=null,transcoded=false,transcodeStart=0,capabilities=null;
let libraries=[],collectionIds=[],queue=[],queuePosition=-1;
let hlsCapabilities=null,hlsJob=null,hlsPlayer=null,playEpoch=0;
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
function stopPlayer(){playEpoch++;playing=false;if(hlsPlayer){hlsPlayer.destroy();hlsPlayer=null;}hlsJob=null;active=null;transcoded=false;transcodeStart=0;clearVideo($("video"));$("photo").removeAttribute("src");$("photo").hidden=true;$("player-card").hidden=true;}
function loggedOut(){user=null;libraries=[];collectionIds=[];queue=[];queuePosition=-1;capabilities=null;hlsCapabilities=null;stopPlayer();$("dashboard").hidden=true;$("login").hidden=false;}
async function showDashboard(profile){user=profile;$("identity").textContent=profile.username+(profile.admin?" · Administrator":" · Viewer");$("scan").hidden=!profile.admin;$("admin-panel").hidden=!profile.admin;$("login").hidden=true;$("dashboard").hidden=false;offset=0;
  capabilities=await api("/api/transcode/capabilities").catch(()=>null);
  hlsCapabilities=await api("/api/hls/capabilities").catch(()=>null);
  await loadLibraries();await loadLibrary();await loadCollections();await loadSessions();if(profile.admin)await loadAccounts();}
async function loadLibraries(){
  libraries=await api("/api/libraries");const select=$("library-filter");select.replaceChildren(new Option("All libraries",""));for(const lib of libraries)select.append(new Option(lib.name+" · "+lib.kind,lib.id));
  $("library-info").textContent=libraries.map(x=>x.id+": "+x.name+" ("+x.kind+")").join(" • ");
}
function query(){return new URLSearchParams({limit:String(limit),offset:String(offset),q:$("search").value,view:$("view").value,...($("library-filter").value?{library:$("library-filter").value}:{})});}
async function loadLibrary(){
  const data=await api("/api/media?"+query());total=data.total;$("media").replaceChildren();
  status(total?total+" media items":"No matching media. An administrator can scan configured libraries.");
  for(const item of data.items){
    const card=document.createElement("article");card.className="item";
    const poster=document.createElement("img");poster.className="poster";poster.alt="";poster.loading="lazy";poster.src="/api/media/"+item.id+"/artwork";poster.onerror=()=>{poster.hidden=true;};card.append(poster);
    const title=document.createElement("h3");title.textContent=item.title;
    const info=document.createElement("small");info.textContent=[item.metadata?.year,item.metadata?.artist,item.metadata?.genre,item.metadata?.rating,item.content_type,(item.size/1048576).toFixed(1)+" MB"].filter(Boolean).join(" · ");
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
  const fields=["title","year","genre","summary","rating","series","season","episode","artist","album","original_title","tagline","studio","director","cast","runtime_minutes"];
  for(const key of fields)form.elements[key].value=item.metadata?.[key]??(key==="title"?item.title:"");
  form.onsubmit=run(async e=>{e.preventDefault();const payload={};for(const k of fields){const value=form.elements[k].value.trim();payload[k]=value?(["year","season","episode","runtime_minutes"].includes(k)?Number(value):value):null;}
    await api("/api/media/"+item.id+"/metadata",{method:"PUT",body:JSON.stringify(payload)});dlg.close();await loadLibrary();});dlg.showModal();
}
async function loadAccounts(){
  const diag=await api("/api/admin/diagnostics");$("diagnostics").textContent=diag.media_count+" media · "+diag.library_count+" libraries · "+diag.account_count+" accounts · "+diag.active_sessions+" active sessions";
  const scan=await api("/api/admin/scan/status");
  $("scan-state").textContent=scan.running?"Scan running":scan.last_finished?"Last scan "+new Date(scan.last_finished*1000).toLocaleString()+(scan.last_error?" · "+scan.last_error:" · "+(scan.last_count??0)+" items"):"No scan since this server started";
  const accounts=await api("/api/admin/users");$("accounts").replaceChildren();
  for(const account of accounts){const row=document.createElement("div");row.className="account";const title=document.createElement("strong");title.textContent=account.username+(account.admin?" (admin)":"");row.append(title);
    if(!account.admin){const label=document.createElement("label"),restricted=document.createElement("input");restricted.type="checkbox";restricted.checked=account.restricted;label.append(restricted," Restrict libraries and content ratings");row.append(label);
      const choices=libraries.map(lib=>{const label=document.createElement("label"),cb=document.createElement("input");cb.type="checkbox";cb.value=lib.id;cb.checked=account.libraries.includes(lib.id);label.append(cb," "+lib.name);row.append(label);return cb;});
      const ageLabel=document.createElement("label"),age=document.createElement("select");
      for(const [value,text] of [[0,"Young children (G / TV-Y / TV-G)"],[1,"Family (PG / TV-PG / TV-Y7)"],[2,"Teen (PG-13 / TV-14)"],[3,"Mature (R / TV-MA)"],[4,"Adult (NC-17)"]]){const opt=document.createElement("option");opt.value=value;opt.textContent=text;age.append(opt);}
      age.value=String(account.max_rating??0);ageLabel.append("Maximum rating (unrated blocked) ",age);row.append(ageLabel);
      row.append(makeButton("Save access",async()=>{await api("/api/admin/users/"+account.id+"/access",{method:"PUT",body:JSON.stringify({restricted:restricted.checked,max_rating:Number(age.value),libraries:choices.filter(c=>c.checked).map(c=>Number(c.value))})});status("Permissions saved.");await loadAccounts();}));
    }
    row.append(makeButton("Revoke sessions",async()=>{if(!confirm("Sign this account out of all sessions?"))return;await api("/api/admin/users/"+account.id+"/revoke",{method:"POST"});if(account.id===user.id)loggedOut();else status("Sessions revoked.");}));$("accounts").append(row);
  }
}
async function loadSessions(){
  const sessions=await api("/api/auth/sessions");$("sessions").replaceChildren();
  for(const s of sessions){const row=document.createElement("div"),text=document.createElement("span");row.className="account";
    text.textContent=(s.current?"This session · ":"")+(s.device||"Unknown device")+" · Last active "+(s.last_seen?new Date(s.last_seen*1000).toLocaleString():"unknown");
    row.append(text,makeButton("Sign out device",async()=>{if(!confirm("Revoke this device session?"))return;await api("/api/auth/sessions/"+s.id,{method:"DELETE"});if(s.current)loggedOut();else await loadSessions();}));$("sessions").append(row);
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
async function loadSubtitles(item,video,offset=0,epoch=playEpoch){
  const [local,embedded]=await Promise.all([api("/api/media/"+item.id+"/subtitles").catch(()=>[]),api("/api/media/"+item.id+"/embedded-subtitles").catch(()=>[])]);
  const tracks=[...local,...embedded];
  if(epoch!==playEpoch||active!==item)return;
  video.querySelectorAll("track").forEach(t=>t.remove());
  for(const track of tracks){if(!track.url?.startsWith("/api/media/"+item.id+"/subtitles/")&&!track.url?.startsWith("/api/media/"+item.id+"/embedded-subtitles/"))continue;
    const t=document.createElement("track");t.kind="subtitles";t.label=track.label;t.srclang=track.language||"und";t.src=track.url+(offset?"?start_ms="+offset:"");video.append(t);
  }
}
function clearVideo(video){video.onloadedmetadata=null;video.pause();video.removeAttribute("src");video.querySelectorAll("track").forEach(t=>t.remove());video.load();if(saveTimer)clearInterval(saveTimer);saveTimer=null;}
async function cancelHls(){
  playEpoch++;
  if(hlsPlayer){hlsPlayer.destroy();hlsPlayer=null;}
  const job=hlsJob;hlsJob=null;$("cancel-hls").hidden=true;$("quality-label").hidden=true;
  if(job)await api("/api/hls/"+job,{method:"DELETE"}).catch(()=>{});
}
function currentAudioStream(){const value=$("audio-stream").value;return value===""?null:Number(value);}
async function loadAudioChoices(item,epoch){
  const selector=$("audio-stream"),label=$("audio-stream-label");
  const previous=selector.dataset.media===String(item.id)?selector.value:"";
  selector.dataset.media=String(item.id);selector.replaceChildren(new Option("Default (first track)",""));label.hidden=true;
  const info=await api("/api/media/"+item.id+"/probe").catch(()=>null);
  if(epoch!==playEpoch||active!==item)return;
  const tracks=(info?.streams||[]).filter(s=>s.codec_type==="audio"&&Number.isInteger(s.index)&&s.index>=0);
  tracks.forEach((s,i)=>selector.append(new Option([s.tags?.title||"Track "+(i+1),s.tags?.language,s.codec_name,s.channels?s.channels+"ch":null].filter(Boolean).join(" · "),String(s.index))));
  if(tracks.some(t=>String(t.index)===previous))selector.value=previous;
  label.hidden=tracks.length<2;
}
async function prepareHls(){
  const item=active,video=$("video");if(!item||!item.content_type.startsWith("video/"))return;
  const mse=window.Hls?.isSupported(),native=video.canPlayType("application/vnd.apple.mpegurl");
  if(!mse&&!native)throw Error("This browser cannot play adaptive HLS.");
  const audioStream=currentAudioStream();
  const saved=saveProgress().catch(()=>{});playing=false;
  const cancelled=cancelHls(),epoch=playEpoch;clearVideo(video);transcoded=true;transcodeStart=0;
  await Promise.all([saved,cancelled]);if(epoch!==playEpoch||active!==item)return;
  $("prepare-hls").hidden=true;$("transcode").hidden=true;$("transcode-1080").hidden=true;$("cancel-hls").hidden=false;
  $("playback-mode").textContent="Preparing three quality renditions. Playback starts after all validate.";
  try {
    const job=await api("/api/media/"+item.id+"/hls",{method:"POST",body:JSON.stringify({start_ms:0,audio_stream:audioStream})});
    if(epoch!==playEpoch||active!==item){await api("/api/hls/"+job.job_id,{method:"DELETE"}).catch(()=>{});return;}
    hlsJob=job.job_id;
    let data=job;
    while(epoch===playEpoch&&hlsJob===job.job_id&&data.state!=="ready"){
      if(data.state==="failed")throw Error(data.error||"HLS generation failed");
      $("playback-mode").textContent=data.state==="encoding_fullhd"?"Preparing 1080p rendition…":data.state==="encoding_high"?"Preparing 720p rendition…":"Preparing 360p rendition…";
      await new Promise(r=>setTimeout(r,1500));
      if(epoch!==playEpoch)return;
      data=await api("/api/hls/"+job.job_id);
    }
    if(epoch!==playEpoch||active!==item)return;
    const url="/api/hls/"+job.job_id+"/master.m3u8";if(data.master_url!==url)throw Error("Invalid adaptive playlist response.");
    const progress=await api("/api/media/"+item.id+"/progress");
    if(epoch!==playEpoch||active!==item)return;
    await loadSubtitles(item,video,0,epoch);if(epoch!==playEpoch||active!==item)return;
    video.onloadedmetadata=()=>{if(epoch===playEpoch&&active===item){if(progress.position_ms&&!progress.completed&&Number.isFinite(video.duration))video.currentTime=Math.min(progress.position_ms/1000,video.duration);playing=true;}};
    if(mse){
      hlsPlayer=new Hls({enableWorker:false,capLevelToPlayerSize:true});
      hlsPlayer.on(Hls.Events.MANIFEST_PARSED,()=>{if(epoch!==playEpoch)return;const q=$("quality");q.replaceChildren(new Option("Auto","-1"));hlsPlayer.levels.forEach((level,i)=>q.append(new Option(level.height+"p",String(i))));$("quality-label").hidden=false;});
      hlsPlayer.on(Hls.Events.ERROR,(_,info)=>{if(info.fatal&&epoch===playEpoch)status("Adaptive playback failed: "+info.type);});
      hlsPlayer.loadSource(url);hlsPlayer.attachMedia(video);
    }else{video.src=url;}
    $("playback-mode").textContent="Adaptive HLS · 360p / 720p / 1080p prepared · Auto selects quality where supported";
    if(saveTimer)clearInterval(saveTimer);saveTimer=setInterval(()=>saveProgress().catch(()=>{}),10000);
  }catch(e){if(epoch===playEpoch){const cancelled=cancelHls(),failureEpoch=playEpoch;await cancelled;if(failureEpoch!==playEpoch||active!==item)return;$("prepare-hls").hidden=false;$("transcode").hidden=!capabilities?.configured;$("transcode-1080").hidden=!capabilities?.configured||!capabilities?.heights?.includes(1080);$("playback-mode").textContent="Adaptive preparation stopped";throw e;}}
}
async function play(item,fromQueue=false,convert=false,height=720){
  const audioStream=convert&&$("audio-stream").dataset.media===String(item.id)?currentAudioStream():null;
  const saved=saveProgress().catch(()=>{});playing=false;
  const cancelled=cancelHls(),epoch=playEpoch,v=$("video");
  clearVideo(v);active=item;transcoded=convert;transcodeStart=0;
  await Promise.all([saved,cancelled]);if(epoch!==playEpoch||active!==item)return;
  if(!fromQueue){queue=[];queuePosition=-1;}
  const progress=await api("/api/media/"+item.id+"/progress");if(epoch!==playEpoch||active!==item)return;
  $("playing-title").textContent=item.title;$("player-card").hidden=false;
  const image=item.content_type.startsWith("image/");$("photo").hidden=!image;v.hidden=image;$("next-track").hidden=queuePosition<0||queuePosition>=queue.length-1;
  $("transcode").hidden=image||!capabilities?.configured;
  $("transcode-1080").hidden=!item.content_type.startsWith("video/")||!capabilities?.configured||!capabilities?.heights?.includes(1080);
  $("prepare-hls").hidden=!item.content_type.startsWith("video/")||!hlsCapabilities?.configured;
  if(image){$("audio-stream-label").hidden=true;$("photo").src="/api/media/"+item.id+"/stream";$("playback-mode").textContent="Original photo";return;}
  if(!convert)void loadAudioChoices(item,epoch);
  $("photo").removeAttribute("src");if(convert&&progress.position_ms&&!progress.completed)transcodeStart=progress.position_ms;
  $("playback-mode").textContent=convert?"Converted H.264/AAC (up to "+height+"p · "+(capabilities?.video_codec||"CPU")+") · seeking limited; start at saved position":"Direct playback · original file";
  await loadSubtitles(item,v,transcodeStart,epoch);if(epoch!==playEpoch||active!==item)return;
  v.onloadedmetadata=()=>{if(epoch===playEpoch&&active===item){if(!convert&&progress.position_ms&&!progress.completed&&Number.isFinite(v.duration))v.currentTime=Math.min(progress.position_ms/1000,v.duration);playing=true;}};
  v.src="/api/media/"+item.id+(convert?"/transcode?start_ms="+transcodeStart+"&height="+height+(audioStream===null?"":"&audio_stream="+audioStream):"/stream");
  saveTimer=setInterval(()=>saveProgress().catch(()=>{}),10000);
}
async function nextTrack(){if(queuePosition>=0&&queuePosition+1<queue.length){queuePosition++;await play(queue[queuePosition],true);}}
$("video").addEventListener("pause",()=>saveProgress().catch(()=>{}));
$("video").addEventListener("ended",()=>saveProgress().then(nextTrack).catch(()=>{}));
$("video").addEventListener("error",()=>{if(active&&!active.content_type.startsWith("image/"))status(transcoded?"Conversion could not play. Check the configured FFmpeg build and server.":capabilities?.configured?"Direct playback failed. Try Convert for browser.":"Direct playback failed. Configure FFmpeg for conversion.");});
$("transcode").onclick=run(()=>active&&play(active,queuePosition>=0,true));
$("transcode-1080").onclick=run(()=>active&&play(active,queuePosition>=0,true,1080));
$("prepare-hls").onclick=run(prepareHls);
$("cancel-hls").onclick=run(()=>active&&play(active,queuePosition>=0));
$("quality").onchange=()=>{if(hlsPlayer)hlsPlayer.currentLevel=Number($("quality").value);};
$("next-track").onclick=run(nextTrack);
$("login-form").addEventListener("submit",async event=>{event.preventDefault();$("login-status").textContent="Signing in…";const password=$("password").value;$("password").value="";
  try{const result=await api("/api/auth/login",{method:"POST",body:JSON.stringify({username:$("username").value,password})});$("login-status").textContent="";await showDashboard(result.user);}catch(e){$("login-status").textContent=e.message;}});
$("scan").onclick=run(async()=>{if(!user?.admin)return;$("scan").disabled=true;status("Scanning local media…");try{await api("/api/admin/scan",{method:"POST"});offset=0;await loadLibrary();await loadAccounts();}finally{$("scan").disabled=false;}});
$("refresh").onclick=run(loadLibrary);$("prev").onclick=()=>{offset=Math.max(0,offset-limit);$("refresh").click();};$("next").onclick=()=>{if(offset+limit<total){offset+=limit;$("refresh").click();}};
$("sessions-refresh").onclick=run(loadSessions);
$("search-btn").onclick=run(async()=>{offset=0;await loadLibrary();});for(const id of ["library-filter","view"])$(id).onchange=$("search-btn").onclick;
$("search").onkeydown=e=>{if(e.key==="Enter")$("search-btn").click();};
$("create-account").onsubmit=run(async e=>{e.preventDefault();const password=$("new-password").value;$("new-password").value="";await api("/api/admin/users",{method:"POST",body:JSON.stringify({username:$("new-username").value,password,admin:$("new-admin").checked})});e.target.reset();await loadAccounts();status("Local account created.");});
$("change-password").onsubmit=run(async e=>{e.preventDefault();const payload={current_password:$("old-password").value,new_password:$("change-new-password").value};e.target.reset();await api("/api/auth/password",{method:"POST",body:JSON.stringify(payload)});loggedOut();$("login-status").textContent="Password changed. Sign in again.";});
$("collection-form").onsubmit=run(async e=>{e.preventDefault();await api("/api/collections",{method:"POST",body:JSON.stringify({name:$("collection-name").value,media_ids:collectionIds.map(x=>x.id)})});collectionIds=[];showSelection();await loadCollections();});
$("clear-collection").onclick=()=>{collectionIds=[];showSelection();};
$("technical-close").onclick=()=>$("technical-dialog").close();
$("metadata-cancel").onclick=()=>$("metadata-dialog").close();
$("logout").onclick=run(async()=>{await saveProgress().catch(()=>{});await cancelHls();await api("/api/auth/logout",{method:"POST"});loggedOut();});
(async()=>{try{const h=await api("/api/health");$("health").textContent="ONLINE · v"+h.version;}catch{$("health").textContent="UNAVAILABLE";}try{await showDashboard(await api("/api/auth/me"));}catch{loggedOut();}})();
