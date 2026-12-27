"use strict";
const $=id=>document.getElementById(id);
let user=null, offset=0, total=0, active=null, playing=false, saveTimer=null;
const limit=24;
async function api(path, options={}){
  const response=await fetch(path,{...options,credentials:"same-origin",headers:{"Content-Type":"application/json",...options.headers}});
  if(!response.ok){let message="Request failed: "+response.status;try{message=(await response.json()).error||message;}catch{}throw Error(message);}
  if(response.status===204)return null;
  return response.json();
}
function loggedOut(){user=null;active=null;playing=false;if(saveTimer)clearInterval(saveTimer);saveTimer=null;
  $("video").pause();$("video").removeAttribute("src");$("video").load();$("player-card").hidden=true;$("dashboard").hidden=true;$("login").hidden=false;}
async function showDashboard(profile){user=profile;$("identity").textContent=profile.username+(profile.admin?" · Administrator":" · Viewer");$("scan").hidden=!profile.admin;$("login").hidden=true;$("dashboard").hidden=false;offset=0;await loadLibrary();}
async function loadLibrary(){
  const data=await api("/api/media?limit="+limit+"&offset="+offset);total=data.total;$("media").replaceChildren();
  $("status").textContent=total?total+" media items":"No indexed media. An administrator can scan the configured media directory.";
  for(const item of data.items){const card=document.createElement("article");card.className="item";const title=document.createElement("h3");title.textContent=item.title;
    const info=document.createElement("small");info.textContent=item.content_type+" · "+(item.size/1048576).toFixed(1)+" MB";const btn=document.createElement("button");btn.textContent="Play";btn.onclick=()=>play(item).catch(e=>{$("status").textContent=e.message;});card.append(title,info,btn);$("media").append(card);}
  $("page").textContent=total?((offset+1)+"–"+Math.min(offset+limit,total)+" of "+total):"0 items";$("prev").disabled=offset===0;$("next").disabled=offset+limit>=total;
}
async function saveProgress(){if(!active||!user||!playing)return;const v=$("video");if(!Number.isFinite(v.currentTime)||!v.src)return;
  const duration=Number.isFinite(v.duration)?Math.max(0,Math.round(v.duration*1000)):null;
  const pos=Math.max(0,Math.round(v.currentTime*1000));await api("/api/media/"+active.id+"/progress",{method:"PUT",body:JSON.stringify({position_ms:duration===null?pos:Math.min(pos,duration),duration_ms:duration,completed:v.ended})});}
async function play(item){await saveProgress().catch(()=>{});const v=$("video");playing=false;v.pause();active=item;
  const progress=await api("/api/media/"+item.id+"/progress");if(active!==item)return;
  $("playing-title").textContent=item.title;$("player-card").hidden=false;v.src="/api/media/"+item.id+"/stream";v.load();
  v.onloadedmetadata=()=>{if(active===item){if(progress.position_ms&&!progress.completed&&Number.isFinite(v.duration))v.currentTime=Math.min(progress.position_ms/1000,v.duration);playing=true;}};
  if(saveTimer)clearInterval(saveTimer);saveTimer=setInterval(()=>saveProgress().catch(()=>{}),10000);}
$("video").addEventListener("pause",()=>saveProgress().catch(()=>{}));
$("video").addEventListener("ended",()=>saveProgress().catch(()=>{}));
$("video").addEventListener("error",()=>{if(active)$("status").textContent="This media could not be played directly by this browser. Transcoding is not implemented yet.";});
$("login-form").addEventListener("submit",async event=>{event.preventDefault();$("login-status").textContent="Signing in…";const password=$("password").value;$("password").value="";
  try{const result=await api("/api/auth/login",{method:"POST",body:JSON.stringify({username:$("username").value,password})});$("login-status").textContent="";await showDashboard(result.user);}catch(e){$("login-status").textContent=e.message;}});
$("scan").onclick=async()=>{if(!user?.admin)return;$("scan").disabled=true;$("status").textContent="Scanning local media…";try{await api("/api/admin/scan",{method:"POST"});offset=0;await loadLibrary();}catch(e){$("status").textContent=e.message;}finally{$("scan").disabled=false;}};
$("refresh").onclick=()=>loadLibrary().catch(e=>{$("status").textContent=e.message;});
$("prev").onclick=()=>{offset=Math.max(0,offset-limit);$("refresh").click();};$("next").onclick=()=>{if(offset+limit<total){offset+=limit;$("refresh").click();}};
$("logout").onclick=async()=>{await saveProgress().catch(()=>{});try{await api("/api/auth/logout",{method:"POST"});loggedOut();}catch(e){$("status").textContent=e.message;}};
(async()=>{try{const h=await api("/api/health");$("health").textContent="ONLINE · v"+h.version;}catch{$("health").textContent="UNAVAILABLE";}try{await showDashboard(await api("/api/auth/me"));}catch{loggedOut();}})();
