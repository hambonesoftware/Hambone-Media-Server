"use strict";
const $=id=>document.getElementById(id);
let user=null, offset=0,total=0,active=null,playing=false,saveTimer=null,transcoded=false,transcodeStart=0,capabilities=null;
let libraries=[],collectionIds=[],queue=[],queuePosition=-1;
let hlsCapabilities=null,hlsJob=null,hlsPlayer=null,playEpoch=0;
let fastState=null,downloadCaps=null,airplayAvailable=false,chapterMediaId=null,chapterItems=[];
let toneSourceId=null,toneSourceDuration=null,toneActive=false,toneSuppressed=false,toneHeight=720;
let queueCanonical=[],shuffleQueue=false,repeatMode="off",slideshowRunning=false,slideshowTimer=null;
const limit=24;
let groupsAvailable=false,facet="",group=null,settingsRoute="settings";
const facetNames={series:"Series",artist:"Artists",album:"Albums",photo_album:"Photo albums",genre:"Genres",duplicates:"Possible duplicates"};
let browseAll=false, sessionEpoch=0, libraryEpoch=0, homeShelfActive=false, providerAvailable=false, providerEnabled=false, artworkTimer=null,artworkEpoch=0,artworkSeen=null,rowView=null;
// Routine counts stay in the page; anything the viewer needs to notice appears as a notice.
let noticeTimer=null;
const status=(msg,routine=false)=>{const line=$("status");line.textContent=msg;line.classList.toggle("notice",!routine&&!!msg);clearTimeout(noticeTimer);if(!routine&&msg)noticeTimer=setTimeout(()=>line.classList.remove("notice"),7000);if(!$("settings-panel").hidden)$("settings-status").textContent=msg;};
const playerMessage=msg=>{$("player-message").textContent=msg;};
async function api(path, options={}){
  const response=await fetch(path,{...options,cache:"no-store",credentials:"same-origin",headers:{"Content-Type":"application/json",...options.headers}});
  if(!response.ok){let message="Request failed: "+response.status;try{message=(await response.json()).error||message;}catch{}if(response.status===401&&user&&path!=="/api/auth/logout"){loggedOut();$("login-status").textContent="Your session ended. Sign in again.";}throw Error(message);}
  if(response.status===204||response.status===201)return null;
  return response.json();
}
const run=fn=>async(...args)=>{try{await fn(...args);}catch(e){status(e.message);const dialog=document.querySelector("dialog[open]");if(dialog){dialog.querySelector(".dialog-error")?.remove();const message=el("p","dialog-error",e.message);message.setAttribute("role","alert");dialog.append(message);}else if(active)playerMessage(e.message);}};
function makeButton(text,fn){const b=document.createElement("button");b.textContent=text;b.type="button";b.onclick=run(fn);return b;}
function stopPlayer(){clearQueue();clearChapters();$("airplay-panel").hidden=true;fastState=null;playEpoch++;playing=false;if(hlsPlayer){hlsPlayer.destroy();hlsPlayer=null;}hlsJob=null;active=null;transcoded=false;transcodeStart=0;clearVideo($("video"));$("photo").removeAttribute("src");$("photo").hidden=true;hidePlayer();playerMessage("");}
function loggedOut(){sessionEpoch++;libraryEpoch++;downloadCaps=null;$("downloads-panel").hidden=true;airplayAvailable=false;$("airplay-panel").hidden=true;closeArtwork();artworkSeen=null;rowView=null;$("artwork-link").hidden=true;$("artwork-progress").hidden=true;$("artwork-attention").hidden=true;providerAvailable=false;providerEnabled=false;groupsAvailable=false;$("first-scan").hidden=true;closeMenus();setSearching(false);facet="";group=null;$("group-links").hidden=true;$("group-navigation").hidden=true;$("provider-panel").hidden=true;$("tmdb-credit").hidden=true;
  for(const id of ["media-detail","technical-dialog","metadata-dialog","home-rows"])if($(id).open)$(id).close();
  for(const id of ["media","spotlight","detail-body","technical-info","collection-list","collection-selection","accounts","sessions","provider-results","sidebar-libraries","resource-status"])$(id).replaceChildren();
  for(const id of ["identity","diagnostics","scan-state","library-info","collection-count","provider-progress","playing-title","status","settings-status","group-title","browse-caption","metadata-heading","first-scan-title","first-scan-lead","first-scan-count","artwork-movies","artwork-shows","provider-state"])$(id).textContent="";
  for(const id of ["password","collection-name","provider-token","search"])$(id).value="";
  for(const id of ["metadata-form","create-account","change-password"])$(id).reset();updateCreateScope();$("metadata-form").onsubmit=null;$("photo").alt="";
  $("library-filter").replaceChildren(new Option("All libraries",""));$("audio-stream").replaceChildren(new Option("Default (first track)",""));delete $("audio-stream").dataset.media;
  user=null;libraries=[];collectionIds=[];queue=[];queuePosition=-1;capabilities=null;hlsCapabilities=null;stopPlayer();$("dashboard").hidden=true;$("login").hidden=false;
}
async function showDashboard(profile){const epoch=++sessionEpoch;user=profile;$("identity").textContent=profile.username+(profile.admin?" · Administrator":" · Viewer");$("scan").hidden=!profile.admin;$("admin-panel").hidden=!profile.admin;$("artwork-link").hidden=!profile.admin;$("login").hidden=true;$("dashboard").hidden=false;offset=0;browseAll=false;$("search").value="";$("view").value="";setSettings(false);$("admin-shortcuts").hidden=!profile.admin;
  const [caps,hcaps]=await Promise.all([api("/api/transcode/capabilities").catch(()=>null),api("/api/hls/capabilities").catch(()=>null)]);if(epoch!==sessionEpoch)return;capabilities=caps;hlsCapabilities=hcaps;
  await Promise.all([loadLibraries(),detectGroups(),loadDownloads(),loadGenres()]);if(epoch!==sessionEpoch)return;await loadLibrary();if(epoch!==sessionEpoch)return;await Promise.all([loadCollections(),loadSessions(),...(profile.admin?[loadAccounts(),loadProvider()]:[])]);
}
async function loadLibraries(){
  const epoch=sessionEpoch, next=await api("/api/libraries");if(epoch!==sessionEpoch||!user)return;libraries=next;const select=$("library-filter");select.replaceChildren(new Option("All libraries",""));for(const lib of libraries)select.append(new Option(lib.name+" · "+lib.kind,lib.id));
  const side=$("sidebar-libraries");side.replaceChildren();
  for(const lib of libraries){const b=makeButton(lib.name,()=>navigate("",String(lib.id)));b.className="side-link";b.dataset.library=String(lib.id);side.append(b);}
  $("library-info").textContent=libraries.map(x=>x.id+": "+x.name+" ("+x.kind+")").join(" • ");
}
function query(){return new URLSearchParams({limit:String(limit),offset:String(offset),q:$("search").value,view:$("view").value,...(rowView||{}),...(facet&&group?{facet,group:group.key,sort:$("group-sort").value}:{}),...($("library-filter").value?{library:$("library-filter").value}:{})});}
function el(tag,className,text){const n=document.createElement(tag);if(className)n.className=className;if(text!=null)n.textContent=String(text);return n;}
function infoLine(item){const m=item.metadata||{};return [m.year,m.rating,m.runtime_minutes?m.runtime_minutes+" min":null,m.series,m.season!=null?"S"+m.season:null,m.episode!=null?"E"+m.episode:null,m.artist,m.genre].filter(Boolean).join(" · ");}
function titleType(item){return item.content_type?.startsWith("image/")?"Photo":item.content_type?.startsWith("audio/")?"Music":item.kind==="show"?"Series":"Movie";}
function posterFrame(item,wide=false){const box=el("div","poster-frame");const fallback=el("div","poster-fallback");fallback.append(el("span","poster-fallback-title",item.title));const img=el("img","poster");img.alt="";img.loading="lazy";const base="/api/media/"+encodeURIComponent(item.id);img.src=base+(wide?"/backdrop":"/artwork");img.onerror=()=>{if(wide&&!img.src.endsWith("/artwork"))img.src=base+"/artwork";else img.hidden=true;};img.onload=()=>{img.hidden=false;};box.append(fallback,img);return box;}
function favoriteButton(item){const button=makeButton(item.favorite?"♥ Favorite":"♡ Favorite",async()=>{const favor=!item.favorite;await api("/api/media/"+item.id+"/favorite",{method:"PUT",body:JSON.stringify({favorite:favor})});item.favorite=favor;button.textContent=favor?"♥ Favorite":"♡ Favorite";button.setAttribute("aria-pressed",String(favor));await loadLibrary();});button.setAttribute("aria-pressed",String(!!item.favorite));return button;}
function addSelection(item){if(!collectionIds.some(x=>x.id===item.id))collectionIds.push(item);showSelection();status("Added to selection · "+collectionIds.length+" selected");}
function progressBar(p){const n=el("progress","watch-progress");n.max=100;n.value=p.duration_ms>0?Math.min(100,Math.max(0,p.position_ms*100/p.duration_ms)):0;n.setAttribute("aria-label","Watch progress");return n;}
function mediaCard(item,p,wide=false){const card=el("article","item");const opener=makeButton("",()=>showDetails(item));opener.className="poster-link";opener.setAttribute("aria-label","Details for "+item.title);opener.append(posterFrame(item,wide));
  const title=el("h3","",item.title),info=el("small","",infoLine(item)||titleType(item));
  const actions=el("div","tile-actions"),primary=makeButton(item.content_type.startsWith("image/")?"View":p?"Resume":"Play",()=>play(item));
  primary.className="tile-play"; const detail=makeButton("Details",()=>showDetails(item));detail.className="quiet";actions.append(primary,detail);card.append(opener,title,info);if(p)card.append(progressBar(p));if(item.favorite){const mark=el("span","fav-indicator","♥");mark.setAttribute("aria-label","Favorite");opener.append(mark);}card.append(actions);return card;}
function appendShelf(title,items,from,progress={}){
  const wide=from.show==="continue";const section=el("section",wide?"shelf shelf-wide":"shelf"),head=el("div","shelf-head"),h=el("h2","",title),btn=makeButton("View all",()=>openRow(from));btn.className="text-button";head.append(h,btn);const row=el("div","shelf-row");const prev=makeButton("‹",()=>row.scrollBy({left:-row.clientWidth*.86,behavior:matchMedia("(prefers-reduced-motion: reduce)").matches?"auto":"smooth"}));const next=makeButton("›",()=>row.scrollBy({left:row.clientWidth*.86,behavior:matchMedia("(prefers-reduced-motion: reduce)").matches?"auto":"smooth"}));prev.className=next.className="shelf-arrow";prev.setAttribute("aria-label","Previous "+title+" titles");next.setAttribute("aria-label","Next "+title+" titles");head.append(prev,next);
  for(const item of items)row.append(mediaCard(item,progress[item.id],wide));section.append(head,row);$("media").append(section);}
// Home rows: three per account, each a choice of what to show and in what order.
let homeRows={rows:[],custom:false},genres=[];
const rowSources={all:"All media",continue:"Continue watching",movies:"Movies",shows:"TV shows",music:"Music",photos:"Photos",favorites:"Favorites"};
const rowSorts={newest:"Recently added",title:"Title A–Z","title-desc":"Title Z–A",year:"Newest release","year-old":"Oldest release",random:"Shuffled"};
function rowSource(row){return row.show==="library"?libraries.find(l=>l.id===row.library)?.name||"Library":row.show==="genre"?genres.find(g=>g.key===row.genre)?.title||"Genre":rowSources[row.show]||"";}
function rowTitle(row){return row.show==="continue"?"Continue watching":row.show==="all"&&row.sort==="newest"?"Recently added":rowSource(row)+" · "+rowSorts[row.sort].toLowerCase().replace(/ a–z| z–a/,m=>m.toUpperCase());}
function rowQuery(row){return {sort:row.sort,...({movies:{kind:"movie"},shows:{kind:"show"},music:{kind:"music"},photos:{kind:"photo"},favorites:{view:"favorites"},continue:{view:"continue"},library:{library:String(row.library)},genre:{facet:"genre",group:row.genre}}[row.show]||{})};}
async function openRow(row){
  if(row.show==="genre"){facet="genre";group={key:row.genre,title:rowSource(row)};offset=0;browseAll=true;rowView=null;$("search").value="";$("view").value="";$("library-filter").value="";$("group-sort").value=row.sort==="random"?"title":row.sort;setSettings(false);groupNav();return loadLibrary();}
  const {view="",library="",...rest}=rowQuery(row);if(rest.sort==="random")rest.sort="title";
  const extra={...rest};Object.defineProperty(extra,"row",{value:{...row,sort:rest.sort}});return navigate(view,library,true,extra);
}
function appendEmptyShelf(row){const section=el("section","shelf"),head=el("div","shelf-head");head.append(el("h2","",rowTitle(row)));section.append(head,el("p","fine","Nothing here yet."));$("media").append(section);}
async function loadGenres(){const epoch=sessionEpoch,page=await api("/api/groups?facet=genre&limit=100").catch(()=>({items:[]}));if(epoch===sessionEpoch&&user)genres=page.items;}
async function openHomeRows(){
  await loadGenres();const current=await api("/api/home");
  $("home-rows-list").replaceChildren(...current.rows.map((row,i)=>{
    const box=el("fieldset","home-row"),show=el("select"),sort=el("select"),a=el("label","","Show"),b=el("label","","Sorted by");box.append(el("legend","","Row "+(i+1)));
    for(const [value,name] of Object.entries(rowSources))show.append(new Option(name,value));
    const group=(name,items)=>{if(!items.length)return;const g=el("optgroup");g.label=name;for(const [value,text] of items)g.append(new Option(text,value));show.append(g);};
    group("Libraries",libraries.map(l=>["library:"+l.id,l.name]));group("Genres",genres.map(g=>["genre:"+g.key,g.title]));
    for(const [value,name] of Object.entries(rowSorts))sort.append(new Option(name,value));
    show.value=row.show==="library"?"library:"+row.library:row.show==="genre"?"genre:"+row.genre:row.show;if(!show.value)show.value="all";sort.value=row.sort;
    a.append(show);b.append(sort);box.append(a,b);return box;}));
  $("home-rows").querySelector(".dialog-error")?.remove();$("home-rows-reset").hidden=!current.custom;$("home-rows").showModal();
}
async function closeHomeRows(){$("home-rows").close();await navigate();}
$("home-rows-form").onsubmit=run(async e=>{e.preventDefault();
  const rows=[...$("home-rows-list").querySelectorAll(".home-row")].map(box=>{const [show,sort]=[...box.querySelectorAll("select")].map(x=>x.value),[kind,id]=show.split(":");return {show:kind,sort,...(kind==="library"?{library:Number(id)}:kind==="genre"?{genre:id}:{})};});
  await api("/api/home",{method:"PUT",body:JSON.stringify({rows})});await closeHomeRows();status("Home screen saved.");});
$("home-rows-reset").onclick=run(async()=>{await api("/api/home",{method:"DELETE"});await closeHomeRows();status("Standard rows restored.");});
$("home-rows-cancel").onclick=()=>$("home-rows").close();
$("home-rows-link").onclick=run(()=>{closeMenus();return openHomeRows();});
function featuredItem(items){const videos=items.filter(item=>item.content_type.startsWith("video/"));const score=item=>{const m=item.metadata||{};return (m.summary?5:0)+(m.tagline?3:0)+(m.year?2:0)+(m.genre?1:0)+(m.runtime_minutes?1:0);};return videos.reduce((best,item)=>!best||score(item)>score(best)?item:best,null)||items[0];}
function setSpotlight(item){
  const root=$("spotlight");root.replaceChildren();root.hidden=!item||!$("settings-panel").hidden;if(!item)return;
  const picture=el("img","hero-picture");picture.alt="";picture.src="/api/media/"+encodeURIComponent(item.id)+"/backdrop";
  let triedPoster=false;picture.onerror=()=>{if(!triedPoster){triedPoster=true;picture.classList.add("hero-poster");picture.src="/api/media/"+encodeURIComponent(item.id)+"/artwork";}else{picture.hidden=true;root.classList.add("no-art");offerArtwork();}};root.classList.remove("no-art");
  const gradient=el("div","hero-gradient"),copy=el("div","hero-copy");copy.append(el("h2","",item.title),el("p","hero-meta",infoLine(item)||titleType(item)));
  if(item.metadata?.tagline||item.metadata?.summary)copy.append(el("p","hero-summary",item.metadata.tagline||item.metadata.summary));
  const actions=el("div","hero-actions"),b=makeButton(item.content_type.startsWith("image/")?"View":"Play",()=>play(item));const details=makeButton("More info",()=>showDetails(item));details.className="quiet";actions.append(b,details);copy.append(actions);root.append(picture,gradient,copy);}
// A new library rarely has artwork yet: point the administrator at the one setting that adds it.
function offerArtwork(){const actions=$("spotlight").querySelector(".hero-actions");if(!actions||!user?.admin||!providerAvailable||providerEnabled||!$("spotlight").classList.contains("no-art")||actions.querySelector(".add-artwork"))return;
  const b=makeButton("Add posters and artwork",()=>{setSettings(true,"artwork");$("provider-key").open=true;$("provider-token").focus();});b.className="quiet add-artwork";actions.append(b);}
function updateSidebar(){const sel=$("library-filter").value,v=$("view").value,q=$("search").value.trim();document.querySelectorAll(".side-link").forEach(b=>{let on=(!$("settings-panel").hidden&&b.id===settingsRoute+"-link");if($("settings-panel").hidden){on=(b.id==="home-link"&&!browseAll&&!sel&&!v&&!q)||(b.id==="all-link"&&browseAll&&!sel&&!v&&!q)||(b.dataset.library===sel&&!!sel)||(b.dataset.view===v&&!!v&&!sel);}if(facet&&$("settings-panel").hidden)on=b.dataset.facet===facet;b.classList.toggle("selected",on);if(on)b.setAttribute("aria-current","page");else b.removeAttribute("aria-current");});}
function setSettings(open,route="settings"){const collections=route==="collections",artwork=route==="artwork";settingsRoute=route;$("workspace").classList.toggle("is-settings",open);$("workspace").classList.toggle("route-artwork",open&&artwork);$("settings-heading").textContent=artwork?"Posters & details":"Manage your media";if(open&&artwork)openArtwork();else closeArtwork();$("settings-panel").hidden=!open;if(!open)$("settings-status").textContent="";if(open)window.scrollTo({top:0,behavior:"auto"});$("settings-link").setAttribute("aria-expanded",String(open));$("media").hidden=open;$("pagination").hidden=open||homeShelfActive;$("spotlight").hidden=open||!homeShelfActive||!$("spotlight").childElementCount;if(open)setSearching(false);$("group-navigation").hidden=open||!facet;if(open&&collections)$("collections").open=true;updateSidebar();if(open&&collections)$("collections").scrollIntoView({block:"nearest"});if(open&&route==="settings"&&user?.admin)void loadDiagnostics().catch(()=>{});}
async function navigate(view="",library="",all=false,row=null){rowView=row;facet="";group=null;groupNav();offset=0;browseAll=all;$("search").value="";$("view").value=view;$("library-filter").value=library;setSettings(false);await loadLibrary();}
async function mediaPage(params){return api("/api/media?"+new URLSearchParams({limit:"20",offset:"0",...params}));}
async function loadLibrary(){
  if(facet&&!group)return loadGroups();
  const epoch=++libraryEpoch;status("Loading your media…",true);$("media").setAttribute("aria-busy","true");let data;try{data=await api("/api/media?"+query());}finally{if(epoch===libraryEpoch)$("media").removeAttribute("aria-busy");}if(epoch!==libraryEpoch||!user)return;
  total=data.total;$("media").replaceChildren();if(data.items.some(item=>item.metadata_source==="tmdb"))$("tmdb-credit").hidden=false;const home=!facet&&!browseAll&&!$("search").value.trim()&&!$("library-filter").value&&!$("view").value&&offset===0;homeShelfActive=home;$("workspace").classList.toggle("is-home",home);$("first-scan").hidden=true;updateSidebar();
  const v=$("view").value,q=$("search").value.trim(),lib=$("library-filter").selectedOptions[0]?.textContent; $("browse-title").textContent=home?"Your library":group?group.title:q?"“"+q+"”":rowView?rowTitle(rowView.row):v?$("view").selectedOptions[0]?.textContent||"":$("library-filter").value?libraries.find(x=>String(x.id)===$("library-filter").value)?.name||lib:"All media";$("browse-caption").textContent=home?"":total===1?"1 title":total?total.toLocaleString()+" titles":"";status("",true);
  if(home){
    $("media").className="library home-shelves";setSpotlight(featuredItem(data.items));
    const chosen=await api("/api/home");if(epoch!==libraryEpoch||!user)return;homeRows=chosen;
    const rows=await Promise.all(chosen.rows.map(row=>mediaPage(rowQuery(row)).catch(()=>({items:[]}))));
    if(epoch!==libraryEpoch||!user)return;
    if(rows.some(page=>page.items.some(item=>item.metadata_source==="tmdb")))$("tmdb-credit").hidden=false;
    for(const [i,row] of chosen.rows.entries()){
      const progress=row.show==="continue"?Object.fromEntries(await Promise.all(rows[i].items.map(async item=>[item.id,await api("/api/media/"+item.id+"/progress").catch(()=>null)]))):{};if(epoch!==libraryEpoch||!user)return;
      if(rows[i].items.length)appendShelf(rowTitle(row),rows[i].items,row,progress);
      else if(chosen.custom&&data.items.length)appendEmptyShelf(row);
    }
    if(data.items.length){const edit=makeButton("Change these rows",openHomeRows);edit.className="text-button change-rows";$("media").append(edit);}
    
  }else{
    $("media").className="library grid-library";setSpotlight(null);
    const progress={};if($("view").value==="continue"){const rows=await Promise.all(data.items.map(async item=>[item.id,await api("/api/media/"+item.id+"/progress").catch(()=>null)]));if(epoch!==libraryEpoch||!user)return;Object.assign(progress,Object.fromEntries(rows));}
    for(const item of data.items)$("media").append(mediaCard(item,progress[item.id]));
  }
  if(!total&&home&&user.admin){setSpotlight(null);void showFirstScan().catch(e=>status(e.message));}
  else if(!total){const empty=el("div","empty-library");const filtered=!home;empty.append(el("h2","",filtered?"Nothing found here yet":"Nothing to watch yet"),el("p","",filtered?"Try a different search or browse your full collection.":"Ask your server administrator to add media folders or give your account access to a library."));const action=makeButton(filtered?"Browse all media":"Check again",()=>filtered?navigate("","",true):navigate());empty.append(action);$("media").append(empty);}
  $("page").textContent=total?((offset+1)+"–"+Math.min(offset+limit,total)+" of "+total):"0 items";$("prev").disabled=offset===0;$("next").disabled=offset+limit>=total;
  $("pagination").hidden=home||!$("settings-panel").hidden;if(group)$("browse-caption").textContent=facet==="duplicates"?"Possible duplicate candidates · "+group.title+" · files unchanged":facetNames[facet]+" · "+group.title;
}
async function detectGroups(){const epoch=sessionEpoch,duplicates=document.querySelector('[data-facet="duplicates"]');const [series,dupes]=await Promise.all([api("/api/groups?facet=series&limit=1").catch(()=>null),api("/api/groups?facet=duplicates&limit=1").catch(()=>null)]);if(epoch!==sessionEpoch||!user)return;groupsAvailable=!!series;$("group-links").hidden=!groupsAvailable;duplicates.hidden=!groupsAvailable||!dupes;}
function groupNav(){const active=!!facet;$("group-navigation").hidden=!active||!$("settings-panel").hidden;$("group-title").textContent=group?group.title:facetNames[facet]||"";$("group-back").hidden=!group;$("group-play").hidden=!group||facet==="duplicates";$("group-play").textContent=facet==="photo_album"?"View album":facet==="album"?"Play album":facet==="artist"?"Play artist":"Play group";$("group-sort-label").hidden=!group;$("view").disabled=active;}
async function browseFacet(next){rowView=null;facet=next;group=null;offset=0;browseAll=true;$("view").value="";$("library-filter").value="";$("search").value="";setSettings(false);groupNav();await loadGroups();}
async function openGroup(item){group=item;offset=0;$("search").value="";$("group-sort").value=facet==="series"?"episode":facet==="photo_album"?"filename":"title";groupNav();await loadLibrary();}
async function loadGroups(){const epoch=++libraryEpoch,params=new URLSearchParams({facet,limit:String(limit),offset:String(offset),q:$("search").value,...($("library-filter").value?{library:$("library-filter").value}:{})});groupNav();status("Loading "+facetNames[facet].toLowerCase()+"…",true);
  const data=await api("/api/groups?"+params);if(epoch!==libraryEpoch||!user)return;homeShelfActive=false;$("workspace").classList.remove("is-home");total=data.total;setSpotlight(null);const root=$("media");root.className="library grid-library group-grid";root.replaceChildren();updateSidebar();$("browse-title").textContent=facetNames[facet]||"Browse";$("browse-caption").textContent=facet==="duplicates"?"Possible matches based on title metadata, not byte-identical files. Nothing is removed.":"Browse "+facetNames[facet].toLowerCase()+" in your library.";
  for(const item of data.items){const card=el("article","item group-card"),button=makeButton("",()=>openGroup(item));button.className="poster-link";button.setAttribute("aria-label","Open "+item.title);button.append(posterFrame({id:item.artwork_id,title:item.title,content_type:"image/"}));card.append(button,el("h3","",item.title),el("small","",item.count+(item.count===1?" title":facet==="duplicates"?" candidates":" titles")+(item.subtitle?" · "+item.subtitle:"")));root.append(card);}
  if(!data.items.length){const empty=el("div","empty-library");empty.append(el("h2","","No groups yet"),el("p","","Try another filter or scan files with metadata."),makeButton("Browse all media",()=>navigate("","",true)));root.append(empty);}
  status("",true);$("page").textContent=total?((offset+1)+"–"+Math.min(offset+limit,total)+" of "+total):"0 groups";$("prev").disabled=offset===0;$("next").disabled=offset+limit>=total;$("pagination").hidden=!$("settings-panel").hidden;
}
document.querySelectorAll("[data-facet]").forEach(button=>button.onclick=run(()=>browseFacet(button.dataset.facet)));
$("group-back").onclick=run(async()=>{group=null;offset=0;$("search").value="";groupNav();await loadGroups();});
$("group-sort").onchange=run(async()=>{offset=0;await loadLibrary();});
$("group-play").onclick=run(async()=>{const b=$("group-play");b.disabled=true;try{await playCurrentGroup();}finally{b.disabled=false;}});
function showDetails(item){const dlg=$("media-detail"),body=$("detail-body"),scene=el("div","detail-scene"),copy=el("div","detail-copy");body.replaceChildren();
  const backdrop=el("div","detail-backdrop"),art=el("img","");art.alt="";art.src="/api/media/"+encodeURIComponent(item.id)+"/backdrop";art.onerror=()=>{art.remove();scene.classList.add("no-backdrop");};backdrop.append(art);body.append(backdrop);
  scene.append(posterFrame(item),copy);const heading=el("h2","",item.title);heading.id="detail-heading";copy.append(heading,el("p","hero-meta",infoLine(item)));
  if(item.metadata?.tagline&&item.metadata.tagline!==item.metadata.summary)copy.append(el("p","detail-tagline",item.metadata.tagline));
  copy.append(el("p","description",item.metadata?.summary||"Available in your private library."));
  const credits=[["Director",item.metadata?.director],["Cast",item.metadata?.cast],["Studio",item.metadata?.studio],["Original title",item.metadata?.original_title],["Album",item.metadata?.album]].filter(x=>x[1]);if(credits.length){const list=el("dl","detail-credits");for(const [name,value] of credits)list.append(el("dt","",name),el("dd","",value));copy.append(list);}
  const primary=makeButton(item.content_type.startsWith("image/")?"View":"Play",()=>{dlg.close();return play(item);}),actions=el("div","detail-actions");const select=makeButton(collectionIds.some(x=>x.id===item.id)?"✓ In selection":"Add to collection",()=>{addSelection(item);select.textContent="✓ In selection";select.disabled=true;});select.disabled=collectionIds.some(x=>x.id===item.id);
  actions.append(primary,favoriteButton(item),select);if(downloadCaps?.eligible){const dl=makeButton("Download original",()=>downloadOriginal(item));dl.disabled=!downloadFits(item);if(dl.disabled)dl.title="This file exceeds the server’s download limit.";actions.append(dl);}copy.append(actions);body.append(scene);
  const advanced=el("details","detail-advanced"),summary=el("summary","","Title settings");advanced.append(summary,makeButton("Technical info",async()=>{const info=await api("/api/media/"+item.id+"/probe");dlg.close();$("technical-info").textContent=JSON.stringify(info,null,2);$("technical-dialog").showModal();}));
  if(user?.admin){advanced.append(makeButton("Edit metadata",()=>{dlg.close();return editMetadata(item);}));if(providerAvailable)advanced.append(makeButton("Find artwork",()=>findArtwork(item,advanced)));}body.append(advanced);
  if(!dlg.open)dlg.showModal();
  if(!item.content_type.startsWith("image/"))void api("/api/media/"+item.id+"/progress").then(p=>{if(!dlg.open||!body.contains(primary)||!p.position_ms||p.completed)return;primary.textContent="Resume";const start=makeButton("Play from start",async()=>{await api("/api/media/"+item.id+"/progress",{method:"PUT",body:JSON.stringify({position_ms:0,duration_ms:p.duration_ms,completed:false})});dlg.close();await play(item);});actions.append(start);copy.append(progressBar(p));}).catch(()=>{});
}
function providerMessage(message){$("provider-state").textContent=message;}
async function loadProvider(){const epoch=sessionEpoch,data=await api("/api/admin/metadata/provider").catch(()=>null);if(epoch!==sessionEpoch||!user?.admin)return;providerAvailable=!!data;$("provider-panel").hidden=!providerAvailable;if(!data)return;providerEnabled=!!(data.enabled&&data.configured);offerArtwork();if(providerEnabled)$("tmdb-credit").hidden=false;}
function renderCandidates(item,holder,result,asked={}){holder.replaceChildren();if(!result.candidates?.length){holder.append(el("p","fine","No matching titles found."));return;}for(const c of result.candidates){const row=el("div","account");row.append(el("strong","",c.title+(c.year?" ("+c.year+")":"")),el("p","fine",c.overview||""));row.append(makeButton("Approve this match",async()=>{await api("/api/admin/media/"+item.id+"/metadata/match",{method:"POST",body:JSON.stringify({tmdb_id:c.id,...asked})});if($("media-detail").open)$("media-detail").close();status("Metadata match saved.");if(settingsRoute==="artwork"&&!$("settings-panel").hidden)await refreshArtwork();else await loadLibrary();}));holder.append(row);}}
// A search box beside the results: file names do not always hold the real title.
async function findArtwork(item,body){
  let holder=body.querySelector(".metadata-candidates");if(!holder){holder=el("section","metadata-candidates");body.append(holder);}
  const form=el("form","match-form"),title=el("input"),year=el("input"),results=el("div"),a=el("label","","Title"),b=el("label","","Year"),go=el("button","quiet","Search TMDB");
  title.maxLength=200;title.required=true;year.inputMode="numeric";year.pattern="[0-9]{4}";year.maxLength=4;year.title="Four digits, or leave empty";a.append(title);b.append(year);form.append(a,b,go);holder.replaceChildren(form,results);
  const search=async asked=>{results.textContent="Searching TMDB…";try{const found=await api("/api/admin/media/"+item.id+"/metadata/search",{method:"POST",body:JSON.stringify(asked||{})});if(!asked){title.value=found.title||found.query?.title||"";year.value=found.year||found.query?.year||"";}renderCandidates(item,results,found,asked||{});}catch(e){results.textContent=e.message;}};
  form.onsubmit=run(async e=>{e.preventDefault();await search({title:title.value.trim(),...(year.value?{year:Number(year.value)}:{})});});
  title.value=item.title||"";await search();
}
// Posters & details: the server downloads by itself; this page follows it.
function closeArtwork(){artworkEpoch++;clearTimeout(artworkTimer);artworkTimer=null;}
function openArtwork(){closeArtwork();void refreshArtwork().catch(e=>providerMessage(e.message));}
async function refreshArtwork(state=null){
  const epoch=++artworkEpoch;clearTimeout(artworkTimer);
  try{state=state||await api("/api/admin/metadata/status");}catch(e){if(epoch===artworkEpoch&&user){providerMessage(e.message);artworkTimer=setTimeout(()=>void refreshArtwork(),5000);}return;}
  if(epoch!==artworkEpoch||!user)return;renderArtwork(state);artworkTimer=setTimeout(()=>void refreshArtwork(),state.job.running?1200:5000);
}
function renderArtwork(state){
  const {job,movies,shows}=state,n=x=>Number(x).toLocaleString(),done=movies.done+shows.done,total=movies.total+shows.total,waiting=movies.waiting+shows.waiting,attention=movies.attention+shows.attention;
  const first=providerEnabled!==state.enabled||artworkSeen===null;providerEnabled=state.enabled;if(state.enabled)$("tmdb-credit").hidden=false;
  if(first)$("provider-key").open=!state.enabled;$("provider-disable").hidden=!state.enabled;
  $("artwork-progress").hidden=!state.enabled;
  $("artwork-movies").textContent=movies.total||!shows.total?n(movies.done)+" of "+n(movies.total)+(movies.total===1?" movie done":" movies done"):n(shows.done)+" of "+n(shows.total)+(shows.total===1?" episode done":" episodes done");
  $("artwork-shows").textContent=movies.total&&shows.total?n(shows.done)+" of "+n(shows.total)+(shows.total===1?" TV episode done":" TV episodes done"):"";
  $("artwork-bar").max=Math.max(1,total);$("artwork-bar").value=done;
  const waitingText=waiting?n(waiting)+" still to download":"";
  const line=job.stopping?"Stopping after this title.":job.running?(job.current?"Downloading "+job.current+". ":"Starting. ")+waitingText:!total?"No movies or TV episodes have been scanned yet.":waiting?waitingText+".":attention?"Finished. "+n(attention)+(attention===1?" title needs":" titles need")+" your help.":"Everything is up to date.";
  if($("provider-progress").textContent!==line)$("provider-progress").textContent=line;
  $("provider-auto").hidden=job.running||!waiting;$("provider-stop").hidden=!job.running;$("provider-stop").disabled=job.stopping;$("provider-retry").hidden=job.running||!attention;
  const message=!state.enabled?"Add your free TMDB key to download posters and descriptions.":job.error||"";if(message||$("provider-state").dataset.kind==="state")providerMessage(message);$("provider-state").dataset.kind="state";
  if(artworkSeen!==null&&artworkSeen!==done)artworkChanged=true;artworkSeen=done;
  const root=$("provider-results"),key=JSON.stringify(state.attention);$("artwork-attention").hidden=!state.enabled||!attention;$("artwork-attention-title").textContent=n(attention)+(attention===1?" title needs":" titles need")+" your help";
  // Leave a search the administrator is in the middle of alone.
  if(root.dataset.key===key||root.querySelector(".metadata-candidates")&&state.attention.some(x=>x.id===Number(root.querySelector(".metadata-candidates").parentElement.dataset.id)))return;
  root.dataset.key=key;root.replaceChildren(...state.attention.map(item=>{const row=el("div","account");row.dataset.id=item.id;const text=el("div");text.append(el("strong","",item.title),el("p","fine",item.reason));const find=makeButton("Find match",async()=>{root.querySelectorAll(".metadata-candidates").forEach(x=>x.remove());await findArtwork(item,row);});find.className="quiet";row.append(text,find);return row;}));
}
let artworkChanged=false;
async function providerWrite(enabled){const token=$("provider-token").value.trim();if(enabled&&!token&&!providerEnabled)throw Error("Paste your TMDB key first.");providerMessage(enabled?"Checking your key with TMDB…":"");
  try{await api("/api/admin/metadata/provider",{method:"PUT",body:JSON.stringify({enabled,...(enabled&&token?{token}:{})})});}catch(e){providerMessage(e.message);return;}
  $("provider-token").value="";providerMessage("");await loadProvider();$("provider-key").open=!enabled;await refreshArtwork();}
$("provider-form").onsubmit=run(async e=>{e.preventDefault();const b=e.submitter;if(b)b.disabled=true;try{await providerWrite(true);}finally{if(b)b.disabled=false;}});
$("provider-disable").onclick=run(async()=>{if(confirm("Remove your TMDB key? Posters already downloaded stay."))await providerWrite(false);});
const artworkJob=(action,body)=>run(async()=>refreshArtwork(await api("/api/admin/metadata/"+action,{method:"POST",body:JSON.stringify(body||{})})));
$("provider-auto").onclick=artworkJob("start");$("provider-retry").onclick=artworkJob("start",{retry:true});$("provider-stop").onclick=artworkJob("stop");
$("detail-x").onclick=()=>$("media-detail").close();
$("settings-link").onclick=()=>setSettings($("settings-panel").hidden||settingsRoute!=="settings");
$("settings-close").onclick=run(async()=>{setSettings(false);if(artworkChanged){artworkChanged=false;await Promise.all([detectGroups(),loadGenres()]);await loadLibrary();}});
$("collections-link").onclick=()=>setSettings(true,"collections");
$("artwork-link").onclick=$("open-artwork").onclick=()=>setSettings(true,"artwork");
$("home-link").onclick=run(()=>navigate());
$("all-link").onclick=run(()=>navigate("","",true));
document.querySelectorAll(".side-link[data-view]").forEach(b=>b.onclick=run(()=>navigate(b.dataset.view)));
$("close-player").onclick=run(async()=>{await saveProgress().catch(()=>{});await cancelHls();stopPlayer();await loadLibrary();});
async function editMetadata(item){
  const dlg=$("metadata-dialog"),form=$("metadata-form");$("metadata-heading").textContent="Edit "+item.title;
  const fields=["title","year","genre","summary","rating","series","season","episode","artist","album","original_title","tagline","studio","director","cast","runtime_minutes"];
  for(const key of fields)form.elements[key].value=item.metadata?.[key]??(key==="title"?item.title:"");
  form.onsubmit=run(async e=>{e.preventDefault();const payload={};for(const k of fields){const value=form.elements[k].value.trim();payload[k]=value?(["year","season","episode","runtime_minutes"].includes(k)?Number(value):value):null;}
    const submit=form.querySelector("button:not([type=button])");submit.disabled=true;try{await api("/api/media/"+item.id+"/metadata",{method:"PUT",body:JSON.stringify(payload)});await loadLibrary();dlg.close();}finally{submit.disabled=false;}});dlg.showModal();
}
async function loadDiagnostics(){const epoch=sessionEpoch,diag=await api("/api/admin/diagnostics");if(epoch!==sessionEpoch||!user?.admin)return;
  $("diagnostics").textContent=diag.media_count+" media · "+diag.library_count+" libraries · "+diag.account_count+" accounts · "+diag.active_sessions+" active sessions";
  const root=$("resource-status");root.replaceChildren();const fields=[diag.encoder_active,diag.encoder_limit,diag.hls_preparing,diag.hls_ready,diag.hls_failed,diag.downloads_active,diag.downloads_limit];root.hidden=fields.some(v=>!Number.isInteger(v));if(root.hidden)return;
  for(const [title,value,detail] of [["Encoder",diag.encoder_active+" / "+diag.encoder_limit+" active",diag.ffmpeg_configured?String(diag.encoder||"cpu").toUpperCase()+" configured":"Direct playback only"],["Adaptive streams",diag.hls_preparing+" preparing · "+diag.hls_ready+" ready",diag.hls_failed+" failed jobs"],["Downloads",diag.downloads_active+" / "+diag.downloads_limit+" active","Original file transfers"]]){const card=el("div","resource-card");card.append(el("span","eyebrow",title),el("strong","",value),el("p","fine",detail));root.append(card);}
}
async function loadAccounts(){
  const epoch=sessionEpoch;await loadDiagnostics();if(epoch!==sessionEpoch||!user?.admin)return;
  const scan=await api("/api/admin/scan/status");if(epoch!==sessionEpoch)return;
  $("scan-state").textContent=scan.running?"Scan running":scan.last_finished?"Last scan "+new Date(scan.last_finished*1000).toLocaleString()+(scan.last_error?" · "+scan.last_error:" · "+(scan.last_count??0)+" items"):"No scan since this server started";
  const accounts=await api("/api/admin/users");if(epoch!==sessionEpoch)return;$("accounts").replaceChildren();
  for(const account of accounts){const row=el("section","account account-card"),header=el("div","account-heading"),title=el("strong","",account.username),role=el("span","role-pill",account.admin?"Administrator":account.restricted?"Restricted viewer":"Viewer");header.append(title,role);row.append(header);
    if(!account.admin){const label=el("label","restriction-switch"),restricted=el("input");restricted.type="checkbox";restricted.checked=account.restricted;label.append(restricted," Restrict libraries and content ratings");row.append(label);
      const access=el("fieldset","access-options"),legend=el("legend","","Library access and age rating");access.append(legend);
      const choices=libraries.map(lib=>{const label=el("label","library-choice"),cb=el("input");cb.type="checkbox";cb.value=lib.id;cb.checked=account.libraries.includes(lib.id);label.append(cb," "+lib.name);access.append(label);return cb;});
      const ageLabel=el("label"),age=el("select");for(const [value,text] of [[0,"Young children (G / TV-Y / TV-G)"],[1,"Family (PG / TV-PG / TV-Y7)"],[2,"Teen (PG-13 / TV-14)"],[3,"Mature (R / TV-MA)"],[4,"Adult (NC-17)"]])age.append(new Option(text,String(value)));
      age.value=String(account.max_rating??0);ageLabel.append("Maximum rating (unrated blocked) ",age);access.append(ageLabel);row.append(access);
      const explain=el("p","fine"),update=()=>{access.disabled=!restricted.checked;explain.textContent=restricted.checked?"Only selected libraries and titles at or below the chosen rating will be visible.":"All libraries and ratings are available to this viewer.";};restricted.onchange=update;update();row.append(explain);
      row.append(makeButton("Save access",async()=>{await api("/api/admin/users/"+account.id+"/access",{method:"PUT",body:JSON.stringify({restricted:restricted.checked,max_rating:Number(age.value),libraries:choices.filter(c=>c.checked).map(c=>Number(c.value))})});status("Permissions saved for "+account.username+".");await loadAccounts();}));
    }else row.append(el("p","fine","Administrator can manage server, metadata, accounts and access."));
    const revoke=makeButton("Revoke sessions",async()=>{if(!confirm("Sign this account out of all sessions?"))return;await api("/api/admin/users/"+account.id+"/revoke",{method:"POST"});if(account.id===user.id)loggedOut();else status("Sessions revoked for "+account.username+".");});revoke.className="quiet";row.append(revoke);$("accounts").append(row);
  }
}
async function loadSessions(){
  const epoch=sessionEpoch,sessions=await api("/api/auth/sessions");if(epoch!==sessionEpoch)return;$("sessions").replaceChildren();
  for(const s of sessions){const row=document.createElement("div"),text=document.createElement("span");row.className="account";
    text.textContent=(s.current?"This session · ":"")+(s.device||"Unknown device")+" · Last active "+(s.last_seen?new Date(s.last_seen*1000).toLocaleString():"unknown");
    row.append(text,makeButton("Sign out device",async()=>{if(!confirm("Revoke this device session?"))return;await api("/api/auth/sessions/"+s.id,{method:"DELETE"});if(s.current)loggedOut();else await loadSessions();}));$("sessions").append(row);
  }
}
function showSelection(){$("collection-count").textContent=collectionIds.length+" selected";const host=$("collection-selection");host.replaceChildren();for(const [index,item] of collectionIds.entries()){const row=el("div","selection-row");row.append(el("span","",item.title||"Title "+item.id));for(const [label,fn,disabled] of [["Move up",()=>{[collectionIds[index-1],collectionIds[index]]=[collectionIds[index],collectionIds[index-1]];showSelection();},index===0],["Move down",()=>{[collectionIds[index+1],collectionIds[index]]=[collectionIds[index],collectionIds[index+1]];showSelection();},index===collectionIds.length-1],["Remove",()=>{collectionIds.splice(index,1);showSelection();},false]]){const b=makeButton(label,fn);b.className="quiet";b.disabled=disabled;row.append(b);}host.append(row);}}
async function loadCollections(){
  const epoch=sessionEpoch,rows=await api("/api/collections");if(epoch!==sessionEpoch)return;$("collection-list").replaceChildren();
  for(const c of rows){const row=document.createElement("div"),name=document.createElement("strong");name.textContent=c.name+" · "+c.media_ids.length+" items";row.className="account";row.append(name,makeButton("Play collection",async()=>{
    // Fetch individually via authenticated lookup so browsing pagination never hides a queue item.
    const list=[];for(const id of c.media_ids){const item=await api("/api/media/"+id).catch(()=>null);if(epoch!==sessionEpoch)return;if(item)list.push(item);}
    if(list.length){setSettings(false);await startQueue(list);}else status("No accessible items in this collection.");
  }),makeButton("Edit selection",async()=>{$("collection-name").value=c.name;const titles=await Promise.all(c.media_ids.map(id=>api("/api/media/"+id).catch(()=>null)));if(epoch!==sessionEpoch)return;collectionIds=titles.filter(Boolean);showSelection();}),makeButton("Delete",async()=>{if(confirm("Remove this collection? Your media files stay untouched.")){await api("/api/collections/"+c.id,{method:"DELETE"});await loadCollections();}}));$("collection-list").append(row);}
}
async function saveProgress(){if(!active||!user||!playing||active.content_type.startsWith("image/"))return;const v=$("video");if(!Number.isFinite(v.currentTime)||!v.src)return;
  const duration=fastState?fastState.sourceDuration:toneActive&&toneSourceDuration!==null?toneSourceDuration:Number.isFinite(v.duration)?Math.max(0,Math.round(v.duration*1000)+transcodeStart):null;
  const pos=Math.max(0,Math.round(v.currentTime*1000)+transcodeStart);await api("/api/media/"+active.id+"/progress",{method:"PUT",body:JSON.stringify({position_ms:duration===null?pos:Math.min(pos,duration),duration_ms:duration,completed:v.ended&&(!transcoded||!!fastState?.complete)})});}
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
  $("airplay-panel").hidden=true;playEpoch++;fastState=null;$("fast-seek-label").hidden=true;$("fast-jump").hidden=true;$("fast-note").textContent="";$("fast-start").disabled=false;$("fast-start").textContent="Start fast stream";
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
  renderChapters(info,item,epoch);const tracks=(info?.streams||[]).filter(s=>s.codec_type==="audio"&&Number.isInteger(s.index)&&s.index>=0);
  tracks.forEach((s,i)=>selector.append(new Option([s.tags?.title||"Track "+(i+1),s.tags?.language,s.codec_name,s.channels?s.channels+"ch":null].filter(Boolean).join(" · "),String(s.index))));
  if(tracks.some(t=>String(t.index)===previous))selector.value=previous;
  label.hidden=tracks.length<2;
}
function clearChapters(){chapterMediaId=null;chapterItems=[];toneSourceId=null;toneSourceDuration=null;toneActive=false;toneSuppressed=false;toneHeight=720;$("tone-map-height").value="720";$("tone-map-seek").value="";$("tone-map-seek").removeAttribute("max");$("tone-map-panel").hidden=true;$("tone-map-note").textContent="";$("chapters-panel").hidden=true;$("chapter-list").replaceChildren();$("chapter-note").textContent="";$("compatibility-notice").hidden=true;$("compatibility-notice").textContent="";}
function timeLabel(ms){const seconds=Math.floor(ms/1000),h=Math.floor(seconds/3600),m=Math.floor(seconds%3600/60),s=seconds%60;return (h?h+":"+String(m).padStart(2,"0"):String(m))+":"+String(s).padStart(2,"0");}
function renderChapters(info,item,epoch){if(epoch!==playEpoch||active!==item)return;chapterMediaId=item.id;chapterItems=(Array.isArray(info?.chapters)?info.chapters:[]).filter(c=>typeof c.title==="string"&&Number.isFinite(c.start_ms)&&Number.isFinite(c.end_ms)&&c.start_ms>=0&&c.end_ms>c.start_ms).slice(0,256);const host=$("chapter-list");host.replaceChildren();
  for(const c of chapterItems){const b=document.createElement("button");b.type="button";b.className="chapter-button";b.textContent=timeLabel(c.start_ms)+" · "+c.title;b.onclick=run(()=>seekChapter(c));host.append(b);}
  const warnings=[],playback=info?.playback||{},duration=Number(info?.format?.duration);toneSourceId=playback.tone_mapping_supported===true&&capabilities?.tone_mapping_supported===true?item.id:null;toneSourceDuration=Number.isFinite(duration)&&duration>0?Math.round(duration*1000):null;
  if(["pq","hlg"].includes(playback.hdr_transfer))warnings.push("Source reports "+playback.hdr_transfer.toUpperCase()+" transfer. "+(toneSourceId===item.id?"Explicit CPU HDR-to-SDR conversion is available; original playback remains unchanged.":"No verified HDR-to-SDR conversion for this source and server build; ordinary conversion may alter colors. Use original playback on a compatible device."));updateToneControls();
  if(Array.isArray(playback.bitmap_subtitle_streams)&&playback.bitmap_subtitle_streams.length&&playback.bitmap_subtitles_supported===false)warnings.push("Bitmap subtitles are not converted or burned in. Use a compatible original player; supported text captions remain available.");
  $("compatibility-notice").textContent=warnings.join(" ");$("compatibility-notice").hidden=!warnings.length;updateChapterMode();
}
async function readChapters(item,epoch){const info=await api("/api/media/"+item.id+"/probe").catch(()=>null);if(info)renderChapters(info,item,epoch);}
function updateChapterMode(){const video=$("video"),current=!!active&&chapterMediaId===active.id&&chapterItems.length>0;$("chapters-panel").hidden=!current;if(!current)return;
  const fast=!!fastState,prepared=!!hlsJob&&!fast,converted=transcoded&&!hlsJob&&!fast&&!toneActive;
  const ready=video.readyState>=1&&Number.isFinite(video.duration)&&!!(video.currentSrc||video.getAttribute("src"));
  $("chapter-note").textContent=toneActive?"Selecting a chapter restarts the CPU SDR conversion at that exact source position.":fast?"Selecting a chapter restarts the fixed stream at that exact source position.":converted?"This conversion has limited seeking. Return to Original or Fast stream to jump to chapters.":prepared?"Seek within this prepared stream’s available source range.":ready?"Choose a chapter to jump to its source time.":"Chapter positions become available when playback loads.";
  for(const b of $("chapter-list").querySelectorAll("button"))b.disabled=converted||(!fast&&!toneActive&&!ready);
}
async function seekChapter(chapter){const video=$("video");if(!active||chapterMediaId!==active.id)return;if(toneActive){await play(active,queuePosition>=0,true,toneHeight,true,chapter.start_ms);return;}if(fastState){await fastHls(chapter.start_ms);return;}
  if(transcoded&&!hlsJob)throw Error("Converted streams have limited seeking. Play Original or Fast stream to jump by chapter.");
  const local=(chapter.start_ms-transcodeStart)/1000;if(video.readyState<1||!Number.isFinite(video.duration)||local<0||local>video.duration)throw Error("This chapter is outside the available playback range. Try Original or Fast stream.");
  video.currentTime=local;
}
$("video").addEventListener("loadedmetadata",updateChapterMode);
$("video").addEventListener("emptied",updateChapterMode);
function supportsTone(item){return !!item&&item.content_type.startsWith("video/")&&capabilities?.tone_mapping_supported===true&&toneSourceId===item.id;}
function updateToneControls(){const supported=supportsTone(active)&&!toneSuppressed,root=$("tone-map-panel");root.hidden=!supported;if(!supported)return;const heights=capabilities?.heights||[];$("tone-map-height").querySelector('option[value="1080"]').disabled=!heights.includes(1080);if(!heights.includes(toneHeight))toneHeight=720;$("tone-map-height").value=String(toneHeight);
  $("tone-map-start").textContent=toneActive?"Restart CPU SDR conversion":"Convert HDR to SDR (CPU)";$("tone-map-seek-label").hidden=!toneActive;$("tone-map-seek-btn").hidden=!toneActive;$("tone-map-note").textContent=toneActive?"CPU SDR conversion selected. Jump or change resolution to restart from source time. Original playback remains available.":"Only this explicit control requests SDR tone mapping.";
  if(toneSourceDuration!==null)$("tone-map-seek").max=String(Math.max(0,(toneSourceDuration-1)/1000));else $("tone-map-seek").removeAttribute("max");
  if(toneActive){$("transcode").hidden=true;$("transcode-1080").hidden=true;}
}
function toneCurrentTime(){const v=$("video");return v.ended?0:Math.max(0,Math.round(transcodeStart+(Number.isFinite(v.currentTime)?v.currentTime*1000:0)));}
$("tone-map-start").onclick=run(()=>{if(supportsTone(active))return play(active,queuePosition>=0,true,Number($("tone-map-height").value),true,toneActive?toneCurrentTime():null);});
$("tone-map-height").onchange=run(async()=>{toneHeight=Number($("tone-map-height").value);if(toneActive&&supportsTone(active))await play(active,queuePosition>=0,true,toneHeight,true,toneCurrentTime());});
$("tone-map-seek-btn").onclick=run(async()=>{const field=$("tone-map-seek"),value=field.valueAsNumber;if(!Number.isFinite(value)||value<0||!field.checkValidity())throw Error("Choose a source time before the end of this title.");if(toneActive&&supportsTone(active))await play(active,queuePosition>=0,true,toneHeight,true,Math.round(value*1000));});
function downloadFits(item){const max=Number(downloadCaps?.max_file_bytes);return !!downloadCaps?.eligible&&(!Number.isFinite(max)||!max||Number(item.size||0)<=max);}
function downloadOriginal(item){if(!downloadFits(item))return;if(!confirm("Save the original file to this device’s Downloads or Files? It might sync through iCloud or another service configured on this device. HMS cannot erase saved copies after logout or access revocation. A local player may need codec support."))return;
  const link=document.createElement("a");link.href="/api/media/"+encodeURIComponent(item.id)+"/download";link.download="";link.hidden=true;document.body.append(link);link.click();link.remove();
}
async function loadDownloads(){const epoch=sessionEpoch,admin=!!user?.admin;const [caps,policy]=await Promise.all([api("/api/downloads/capabilities").catch(()=>null),admin?api("/api/admin/downloads/policy").catch(()=>null):Promise.resolve(null)]);if(epoch!==sessionEpoch||!user)return;downloadCaps=caps;$("downloads-panel").hidden=!policy||!user.admin;if(policy){$("download-policy-state").textContent=policy.enabled?"Enabled for unrestricted accounts.":"Downloads are disabled.";$("downloads-enable").disabled=policy.enabled;$("downloads-disable").disabled=!policy.enabled;}}
function updateAirPlay(){const video=$("video"),native=typeof video.webkitShowPlaybackTargetPicker==="function";const direct=!transcoded&&!hlsJob,nativeHls=!!hlsJob&&!hlsPlayer;$("airplay-panel").hidden=!(native&&airplayAvailable&&active&&!active.content_type.startsWith("image/")&&(direct||nativeHls)&&(video.currentSrc||video.getAttribute("src"))); }
$("video").addEventListener("webkitplaybacktargetavailabilitychanged",e=>{airplayAvailable=e.availability==="available";updateAirPlay();});
$("video").addEventListener("loadedmetadata",updateAirPlay);
$("video").addEventListener("emptied",updateAirPlay);
$("airplay").onclick=run(()=>{if($("airplay-panel").hidden)return;try{$("video").webkitShowPlaybackTargetPicker();}catch{playerMessage("AirPlay is unavailable for this media or receiver.");}});
async function updateDownloadPolicy(enabled){if(!user?.admin)return;if(enabled&&!confirm("Allow unrestricted local accounts to save files onto their devices? Copies already saved cannot be revoked."))return;await api("/api/admin/downloads/policy",{method:"PUT",body:JSON.stringify({enabled})});await loadDownloads();}
$("downloads-enable").onclick=run(()=>updateDownloadPolicy(true));$("downloads-disable").onclick=run(()=>updateDownloadPolicy(false));
function supportsFast(item){return item?.content_type?.startsWith("video/")&&hlsCapabilities?.configured&&hlsCapabilities?.modes?.includes("incremental");}
function fastSourceTime(){return Math.max(0,Math.round(transcodeStart+($("video").currentTime||0)*1000));}
async function fastHls(requestedStart=null){
  const item=active,video=$("video");if(!supportsFast(item))return;toneSuppressed=true;updateToneControls();
  const native=video.canPlayType("application/vnd.apple.mpegurl"),mse=window.Hls?.isSupported();if(!native&&!mse){toneSuppressed=false;updateToneControls();throw Error("This browser cannot play HLS.");}
  const profile=$("fast-profile").value,quality={low:"360p",high:"720p",fullhd:"1080p"}[profile];if(!quality)throw Error("Choose a fixed quality.");
  const prior=fastState,initial=requestedStart!==null?requestedStart:playing?fastSourceTime():null;
  const audioStream=currentAudioStream(),saved=saveProgress().catch(()=>{});playing=false;toneActive=false;
  const cancelled=cancelHls(),epoch=playEpoch;clearVideo(video);transcoded=true;transcodeStart=0;
  $("playback-options").open=true;$("fast-controls").hidden=false;$("fast-start").disabled=true;$("cancel-hls").hidden=false;$("direct").hidden=false;
  $("prepare-hls").hidden=true;$("transcode").hidden=true;$("transcode-1080").hidden=true;$("fast-note").textContent="Requesting "+quality+" fixed stream…";
  playerMessage("");
  try{
    await Promise.all([saved,cancelled]);if(epoch!==playEpoch||active!==item)return;
    const [progress,probe]=await Promise.all([api("/api/media/"+item.id+"/progress"),api("/api/media/"+item.id+"/probe").catch(()=>null)]);
    if(epoch!==playEpoch||active!==item)return;
    renderChapters(probe,item,epoch);const dur=Number(probe?.format?.duration),sourceDuration=Number.isFinite(dur)&&dur>0?Math.round(dur*1000):prior?.sourceDuration??null;
    const start=initial===null?(!progress.completed?progress.position_ms||0:0):initial;
    if(!Number.isFinite(start)||start<0||sourceDuration!==null&&start>=sourceDuration)throw Error("Choose a source time before the end of the title.");
    transcodeStart=Math.round(start);fastState={profile,sourceDuration,complete:false};updateChapterMode();$("fast-seek").value=(transcodeStart/1000).toFixed(1);if(sourceDuration!==null)$("fast-seek").max=String(Math.max(0,(sourceDuration-1)/1000));else $("fast-seek").removeAttribute("max");
    $("fast-seek-label").hidden=false;$("fast-jump").hidden=false;
    $("playback-mode").textContent="Preparing first fast-stream segment…";
    const job=await api("/api/media/"+item.id+"/hls",{method:"POST",body:JSON.stringify({mode:"incremental",profile,start_ms:transcodeStart,audio_stream:audioStream})});
    if(epoch!==playEpoch||active!==item){await api("/api/hls/"+job.job_id,{method:"DELETE"}).catch(()=>{});return;}
    hlsJob=job.job_id;let data=job;
    while(epoch===playEpoch&&hlsJob===job.job_id&&!["streaming","ready"].includes(data.state)){
      if(data.state==="failed")throw Error(data.error||"Fast stream generation failed");
      await new Promise(r=>setTimeout(r,500));if(epoch!==playEpoch)return;data=await api("/api/hls/"+job.job_id);
    }
    if(epoch!==playEpoch||active!==item)return;
    const url="/api/hls/"+job.job_id+"/master.m3u8";if(data.master_url!==url)throw Error("Invalid fast stream playlist.");
    fastState.complete=data.state==="ready";updateChapterMode();
    await loadSubtitles(item,video,transcodeStart,epoch);if(epoch!==playEpoch||active!==item)return;
    video.onloadedmetadata=()=>{if(epoch===playEpoch&&active===item){video.currentTime=0;playing=true;startPlayback(video);}};
    if(!native&&mse){hlsPlayer=new Hls({enableWorker:false,startPosition:0});hlsPlayer.on(Hls.Events.ERROR,(_,info)=>{if(info.fatal&&epoch===playEpoch){playerMessage("Fast stream could not play. Choose a different fixed quality or play original.");$("fast-start").disabled=false;}});hlsPlayer.loadSource(url);hlsPlayer.attachMedia(video);}
    else video.src=url;
    $("playback-mode").textContent="Fast stream · "+quality+" fixed · starts at "+(transcodeStart/1000).toFixed(1)+" s";
    $("fast-note").textContent=fastState.complete?"All segments ready.":"Playback is ready; remaining segments are still encoding.";
    $("fast-start").disabled=false;$("fast-start").textContent="Restart fast stream";
    if(saveTimer)clearInterval(saveTimer);saveTimer=setInterval(()=>saveProgress().catch(()=>{}),10000);
    while(epoch===playEpoch&&hlsJob===job.job_id&&data.state!=="ready"){
      await new Promise(r=>setTimeout(r,1500));if(epoch!==playEpoch)return;data=await api("/api/hls/"+job.job_id);if(data.state==="failed")throw Error(data.error||"Fast stream ended unexpectedly.");
    }
    if(epoch===playEpoch&&fastState){fastState.complete=true;$("fast-note").textContent="All segments ready.";if(video.ended)await saveProgress().catch(()=>{});}
  }catch(e){
    if(epoch!==playEpoch||active!==item)return;
    const stop=cancelHls(),failureEpoch=playEpoch;clearVideo(video);await stop;if(failureEpoch!==playEpoch||active!==item)return;
    $("prepare-hls").hidden=false;$("fast-controls").hidden=false;$("fast-start").disabled=false;$("direct").hidden=false;$("transcode").hidden=!capabilities?.configured;$("transcode-1080").hidden=!capabilities?.configured||!capabilities?.heights?.includes(1080);
    toneSuppressed=false;updateToneControls();$("playback-mode").textContent="Fast stream stopped";playerMessage(e.message);
  }
}
$("fast-start").onclick=run(()=>fastHls());
$("fast-jump").onclick=run(async()=>{const value=$("fast-seek").valueAsNumber;if(!Number.isFinite(value)||value<0||!$("fast-seek").checkValidity())throw Error("Enter a valid source time.");await fastHls(Math.round(value*1000));});
$("fast-profile").onchange=run(async()=>{if(fastState)await fastHls(fastSourceTime());});
async function prepareHls(){
  const item=active,video=$("video");if(!item||!item.content_type.startsWith("video/"))return;toneSuppressed=true;updateToneControls();
  const mse=window.Hls?.isSupported(),native=video.canPlayType("application/vnd.apple.mpegurl");
  if(!mse&&!native){toneSuppressed=false;updateToneControls();throw Error("This browser cannot play adaptive HLS.");}
  const audioStream=currentAudioStream();
  const saved=saveProgress().catch(()=>{});playing=false;toneActive=false;
  const cancelled=cancelHls(),epoch=playEpoch;clearVideo(video);transcoded=true;transcodeStart=0;
  await Promise.all([saved,cancelled]);if(epoch!==playEpoch||active!==item)return;
  $("playback-options").open=true;$("fast-controls").hidden=true;$("prepare-hls").hidden=true;$("transcode").hidden=true;$("transcode-1080").hidden=true;$("cancel-hls").hidden=false;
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
    if(epoch!==playEpoch||active!==item)return;void readChapters(item,epoch);
    await loadSubtitles(item,video,0,epoch);if(epoch!==playEpoch||active!==item)return;
    video.onloadedmetadata=()=>{if(epoch===playEpoch&&active===item){if(progress.position_ms&&!progress.completed&&Number.isFinite(video.duration))video.currentTime=Math.min(progress.position_ms/1000,video.duration);playing=true;startPlayback(video);}};
    if(mse){
      hlsPlayer=new Hls({enableWorker:false,capLevelToPlayerSize:true});
      hlsPlayer.on(Hls.Events.MANIFEST_PARSED,()=>{if(epoch!==playEpoch)return;const q=$("quality");q.replaceChildren(new Option("Auto","-1"));hlsPlayer.levels.forEach((level,i)=>q.append(new Option(level.height+"p",String(i))));$("quality-label").hidden=false;});
      hlsPlayer.on(Hls.Events.ERROR,(_,info)=>{if(info.fatal&&epoch===playEpoch)playerMessage("Adaptive playback failed. Try the original or change quality.");});
      hlsPlayer.loadSource(url);hlsPlayer.attachMedia(video);
    }else{video.src=url;}
    $("playback-mode").textContent="Adaptive HLS · 360p / 720p / 1080p prepared · Auto selects quality where supported";updateChapterMode();
    if(saveTimer)clearInterval(saveTimer);saveTimer=setInterval(()=>saveProgress().catch(()=>{}),10000);
  }catch(e){if(epoch===playEpoch){const cancelled=cancelHls(),failureEpoch=playEpoch;await cancelled;if(failureEpoch!==playEpoch||active!==item)return;$("prepare-hls").hidden=false;$("fast-controls").hidden=!supportsFast(item);$("transcode").hidden=!capabilities?.configured;$("transcode-1080").hidden=!capabilities?.configured||!capabilities?.heights?.includes(1080);toneSuppressed=false;updateToneControls();$("playback-mode").textContent="Adaptive preparation stopped";throw e;}}
}
// Play means play. Browsers that block it leave their own play button on screen.
function startPlayback(video){video.play().catch(e=>{if(e.name==="NotAllowedError")playerMessage("Press play to start.");});}
async function play(item,fromQueue=false,convert=false,height=720,toneMap=false,sourceStartMs=null){
  if(toneMap&&(!convert||!supportsTone(item)))throw Error("HDR-to-SDR conversion is not available for this source.");
  if(sourceStartMs!==null&&(!Number.isFinite(sourceStartMs)||sourceStartMs<0||toneSourceDuration!==null&&sourceStartMs>=toneSourceDuration))throw Error("Choose a source time before the end of this title.");
  clearSlideshowTimer();
  playerMessage("");const audioStream=convert&&$("audio-stream").dataset.media===String(item.id)?currentAudioStream():null;
  const saved=saveProgress().catch(()=>{}),keepOptions=active===item&&$("playback-options").open;playing=false;
  const cancelled=cancelHls(),epoch=playEpoch,v=$("video");
  clearVideo(v);if(chapterMediaId!==item.id)clearChapters();active=item;transcoded=convert;toneActive=toneMap;toneSuppressed=false;if(toneMap)toneHeight=height;transcodeStart=0;updateChapterMode();
  await Promise.all([saved,cancelled]);if(epoch!==playEpoch||active!==item)return;
  if(!fromQueue)clearQueue();
  const progress=await api("/api/media/"+item.id+"/progress");if(epoch!==playEpoch||active!==item)return;
  $("playing-title").textContent=item.title;showPlayer(fromQueue);$("playback-options").open=convert||keepOptions;$("direct").hidden=!convert;
  const image=item.content_type.startsWith("image/");$("photo").hidden=!image;v.hidden=image;
  clearSlideshowTimer();$("playback-options").hidden=image;const audio=item.content_type.startsWith("audio/");$("audio-cover").hidden=!audio;$("audio-cover").replaceChildren();$("player-card").classList.toggle("audio-mode",audio);$("player-card").classList.toggle("photo-mode",image);if(audio){$("audio-cover").append(posterFrame(item));}
  updateQueueControls();
  $("transcode").hidden=image||!capabilities?.configured;
  $("transcode-1080").hidden=!item.content_type.startsWith("video/")||!capabilities?.configured||!capabilities?.heights?.includes(1080);
  $("prepare-hls").hidden=!item.content_type.startsWith("video/")||!hlsCapabilities?.configured;$("fast-controls").hidden=!supportsFast(item);
  if(image){$("airplay-panel").hidden=true;$("audio-stream-label").hidden=true;$("photo").src="/api/media/"+item.id+"/stream";$("photo").alt=item.title;$("playback-mode").textContent=queuePosition>=0?"Original photo · "+(queuePosition+1)+" of "+queue.length:"Original photo";scheduleSlideshow();return;}
  if(!convert)void loadAudioChoices(item,epoch);else if(chapterMediaId!==item.id)void readChapters(item,epoch);
  $("photo").removeAttribute("src");if(convert)transcodeStart=sourceStartMs!==null?Math.round(sourceStartMs):progress.position_ms&&!progress.completed?progress.position_ms:0;if(toneMap)$("tone-map-seek").value=(transcodeStart/1000).toFixed(1);updateToneControls();
  $("playback-mode").textContent=toneMap?"HDR to SDR · CPU H.264/AAC · up to "+height+"p · source "+(transcodeStart/1000).toFixed(1)+" s":convert?"Converted H.264/AAC (up to "+height+"p · "+(capabilities?.video_codec||"CPU")+") · seeking limited; start at saved position":"Original file";
  await loadSubtitles(item,v,transcodeStart,epoch);if(epoch!==playEpoch||active!==item)return;
  v.onloadedmetadata=()=>{if(epoch===playEpoch&&active===item){if(!convert&&progress.position_ms&&!progress.completed&&Number.isFinite(v.duration))v.currentTime=Math.min(progress.position_ms/1000,v.duration);playing=true;startPlayback(v);}};
  v.src="/api/media/"+item.id+(convert?"/transcode?start_ms="+transcodeStart+"&height="+height+(audioStream===null?"":"&audio_stream="+audioStream)+(toneMap?"&tone_map=true":""):"/stream");
  saveTimer=setInterval(()=>saveProgress().catch(()=>{}),10000);
}
function clearSlideshowTimer(){if(slideshowTimer!==null){clearTimeout(slideshowTimer);slideshowTimer=null;}}
function clearQueue(){clearSlideshowTimer();queue=[];queueCanonical=[];queuePosition=-1;shuffleQueue=false;repeatMode="off";slideshowRunning=false;$("queue-controls").hidden=true;$("queue-status").textContent="";$("audio-cover").replaceChildren();$("slideshow").setAttribute("aria-pressed","false");$("shuffle").setAttribute("aria-pressed","false");$("repeat-mode").value="off";}
function allPhotos(){return queue.length>1&&queue.every(item=>item.content_type.startsWith("image/"));}
function updateQueueControls(){const on=queuePosition>=0&&queue.length>0;$("queue-controls").hidden=!on;if(!on)return;$("queue-status").textContent="Queue · "+(queuePosition+1)+" of "+queue.length;$("prev-track").hidden=false;$("next-track").hidden=false;$("prev-track").disabled=queuePosition===0&&repeatMode!=="all";$("next-track").disabled=queuePosition===queue.length-1&&repeatMode!=="all";$("shuffle").disabled=queue.length<2;$("shuffle").textContent=shuffleQueue?"Shuffle on":"Shuffle off";$("shuffle").setAttribute("aria-pressed",String(shuffleQueue));$("repeat-mode").querySelector('option[value="one"]').disabled=allPhotos();if(allPhotos()&&repeatMode==="one")repeatMode="off";$("repeat-mode").value=repeatMode;$("slideshow").hidden=!allPhotos();$("slideshow").textContent=slideshowRunning?"Pause slideshow":"Start slideshow (3 s)";$("slideshow").setAttribute("aria-pressed",String(slideshowRunning));}
async function startQueue(items){clearQueue();dockPlayer(false);queue=items.slice();queueCanonical=items.slice();queuePosition=0;await play(queue[0],true);}
async function playCurrentGroup(){if(!facet||!group)return;const selectedGroup=group,epoch=sessionEpoch,params={facet,group:group.key,sort:$("group-sort").value,q:$("search").value,...($("library-filter").value?{library:$("library-filter").value}:{})};let offset=0,list=[];
  for(;;){const result=await api("/api/media?"+new URLSearchParams({...params,limit:"100",offset:String(offset)}));if(epoch!==sessionEpoch||!user||group!==selectedGroup)return;if(result.total>500)throw Error("Filter this group to 500 titles or fewer before starting a queue.");list.push(...result.items);if(!result.items.length||list.length>=result.total)break;offset+=result.items.length;}
  if(!list.length)throw Error("No available titles in this group.");await startQueue(list);
}
function scheduleSlideshow(){clearSlideshowTimer();if(!slideshowRunning||!allPhotos()||!active?.content_type.startsWith("image/"))return;slideshowTimer=setTimeout(()=>{slideshowTimer=null;nextTrack(true).catch(e=>{slideshowRunning=false;updateQueueControls();playerMessage(e.message);});},3000);}
async function nextTrack(automatic=false){if(queuePosition<0)return;clearSlideshowTimer();if(automatic&&repeatMode==="one"&&!allPhotos()){const epoch=playEpoch,item=queue[queuePosition],tone=toneActive,height=toneHeight;playing=false;await api("/api/media/"+item.id+"/progress",{method:"PUT",body:JSON.stringify({position_ms:0,duration_ms:null,completed:false})});if(epoch===playEpoch&&queue[queuePosition]===item)await play(item,true,tone,height,tone,tone?0:null);return;}
  const next=queuePosition+1;if(next<queue.length)queuePosition=next;else if(repeatMode==="all")queuePosition=0;else{slideshowRunning=false;updateQueueControls();return;}await play(queue[queuePosition],true);
}
async function previousTrack(){if(queuePosition<0)return;clearSlideshowTimer();if(queuePosition>0)queuePosition--;else if(repeatMode==="all")queuePosition=queue.length-1;else return;await play(queue[queuePosition],true);}
function toggleShuffle(){if(queuePosition<0||queue.length<2)return;const current=queue[queuePosition];shuffleQueue=!shuffleQueue;
  if(shuffleQueue){const rest=queueCanonical.filter(item=>item.id!==current.id);for(let i=rest.length-1;i>0;i--){const j=Math.floor(Math.random()*(i+1));[rest[i],rest[j]]=[rest[j],rest[i]];}queue=[current,...rest];queuePosition=0;}else{queue=queueCanonical.slice();queuePosition=queue.findIndex(item=>item.id===current.id);}updateQueueControls();scheduleSlideshow();}
$("prev-track").onclick=run(previousTrack);$("shuffle").onclick=toggleShuffle;$("repeat-mode").onchange=()=>{repeatMode=$("repeat-mode").value;updateQueueControls();};$("slideshow").onclick=()=>{if(!allPhotos())return;slideshowRunning=!slideshowRunning;updateQueueControls();scheduleSlideshow();};
$("photo").addEventListener("error",()=>{if(active?.content_type.startsWith("image/")&&$("photo").getAttribute("src")==="/api/media/"+active.id+"/stream"){slideshowRunning=false;clearSlideshowTimer();updateQueueControls();playerMessage("This photo could not be opened. Try another title or original format.");}});
$("video").addEventListener("pause",()=>saveProgress().catch(()=>{}));
$("video").addEventListener("ended",()=>{const epoch=playEpoch;saveProgress().then(()=>{if(epoch===playEpoch)return nextTrack(true);}).catch(()=>{});});
$("video").addEventListener("error",()=>{if(active&&$("video").getAttribute("src")&&!active.content_type.startsWith("image/")){$("playback-options").open=true;if(toneActive)$("tone-map-note").textContent="SDR conversion could not play. No automatic fallback was selected.";playerMessage(toneActive?"HDR-to-SDR conversion could not play. Try original playback or check the configured CPU FFmpeg build.":fastState?"Fast stream could not play. Try another fixed quality or the original.":transcoded?"Conversion could not play. Check the configured FFmpeg build and server.":capabilities?.configured?"Direct playback failed. Try Convert for browser.":"Direct playback failed. Configure FFmpeg for conversion.");}});
$("direct").onclick=run(()=>active&&play(active,queuePosition>=0));
$("transcode").onclick=run(()=>active&&play(active,queuePosition>=0,true,720,toneActive));
$("transcode-1080").onclick=run(()=>active&&play(active,queuePosition>=0,true,1080,toneActive));
$("prepare-hls").onclick=run(prepareHls);
$("cancel-hls").onclick=run(()=>active&&play(active,queuePosition>=0));
$("quality").onchange=()=>{if(hlsPlayer)hlsPlayer.currentLevel=Number($("quality").value);};
$("next-track").onclick=run(()=>nextTrack(false));
$("login-form").addEventListener("submit",async event=>{event.preventDefault();$("login-status").textContent="Signing in…";const password=$("password").value;$("password").value="";
  try{const result=await api("/api/auth/login",{method:"POST",body:JSON.stringify({username:$("username").value,password})});$("login-status").textContent="";await showDashboard(result.user);}catch(e){$("login-status").textContent=e.message;}});
$("scan").onclick=run(()=>scanLibrary());
$("refresh").onclick=run(async()=>{await loadLibrary();if(user?.admin&&!$("settings-panel").hidden)await loadDiagnostics();});$("prev").onclick=()=>{offset=Math.max(0,offset-limit);$("refresh").click();};$("next").onclick=()=>{if(offset+limit<total){offset+=limit;$("refresh").click();}};
$("sessions-refresh").onclick=run(loadSessions);
$("search-btn").onclick=run(async()=>{rowView=null;offset=0;browseAll=true;setSettings(false);await loadLibrary();});for(const id of ["library-filter","view"])$(id).onchange=$("search-btn").onclick;
$("search").onkeydown=e=>{if(e.key==="Enter")$("search-btn").click();};document.addEventListener("keydown",e=>{if(e.key==="/"&&!e.ctrlKey&&!e.metaKey&&!["INPUT","TEXTAREA","SELECT"].includes(document.activeElement?.tagName)&&!document.querySelector("dialog[open]")&&user&&$("player-card").inert!==true&&!document.body.classList.contains("screening")){e.preventDefault();if(!$("settings-panel").hidden)setSettings(false);setSearching(true);$("search").focus();}});
function updateCreateScope(){const admin=$("new-admin").checked,restricted=$("viewer-restricted").checked;const field=$("new-viewer-scope");field.hidden=admin;field.disabled=admin;$("new-scope-note").textContent=admin?"Administrators can manage the server, accounts and all media.":restricted?"This viewer will not see any media until you grant libraries in their account card.":"This viewer will be able to browse all libraries and ratings.";}
$("new-admin").onchange=updateCreateScope;$("viewer-restricted").onchange=updateCreateScope;$("viewer-unrestricted").onchange=updateCreateScope;updateCreateScope();
$("create-account").onsubmit=run(async e=>{e.preventDefault();if(!user?.admin)return;const form=e.target,submit=form.querySelector("button"),password=$("new-password").value,admin=$("new-admin").checked,restricted=$("viewer-restricted").checked;
  const payload={username:$("new-username").value,password,admin,...(admin?{}:restricted?{restricted:true,libraries:[],max_rating:0}:{restricted:false})};
  $("new-password").value="";submit.disabled=true;try{await api("/api/admin/users",{method:"POST",body:JSON.stringify(payload)});form.reset();updateCreateScope();await loadAccounts();status(admin?"Administrator created.":restricted?"Restricted viewer created. Grant library access in their account card.":"Unrestricted adult viewer created.");}finally{submit.disabled=false;}
});
$("change-password").onsubmit=run(async e=>{e.preventDefault();const payload={current_password:$("old-password").value,new_password:$("change-new-password").value};e.target.reset();await api("/api/auth/password",{method:"POST",body:JSON.stringify(payload)});loggedOut();$("login-status").textContent="Password changed. Sign in again.";});
$("collection-form").onsubmit=run(async e=>{e.preventDefault();if(!collectionIds.length){status("Choose at least one title for this collection.");return;}await api("/api/collections",{method:"POST",body:JSON.stringify({name:$("collection-name").value,media_ids:collectionIds.map(x=>x.id)})});collectionIds=[];$("collection-name").value="";showSelection();await loadCollections();status("Collection saved.");});
$("clear-collection").onclick=()=>{collectionIds=[];showSelection();};
$("technical-close").onclick=()=>$("technical-dialog").close();
$("metadata-cancel").onclick=()=>$("metadata-dialog").close();
$("logout").onclick=run(async()=>{await saveProgress().catch(()=>{});await cancelHls();try{await api("/api/auth/logout",{method:"POST"});loggedOut();$("login-status").textContent="Signed out.";}catch{loggedOut();$("login-status").textContent="Screen cleared. Server could not confirm session revocation; reconnect and sign out again.";}});
for(const dialog of document.querySelectorAll("dialog"))dialog.addEventListener("close",()=>dialog.querySelector(".dialog-error")?.remove());
window.addEventListener("offline",()=>{if(user){loggedOut();$("login-status").textContent="Server connection lost. Reconnect to sign in.";}$("health").textContent="OFFLINE";$("health").dataset.offline="true";});
window.addEventListener("online",async()=>{try{const h=await api("/api/health");$("health").textContent="ONLINE · v"+h.version;$("health").dataset.offline="false";}catch{$("health").textContent="UNAVAILABLE";$("health").dataset.offline="true";}});

// Navigation menus and search
function closeMenus(){for(const menu of document.querySelectorAll(".menu"))menu.open=false;}
for(const menu of document.querySelectorAll(".menu")){
  menu.addEventListener("toggle",()=>{if(menu.open)for(const other of document.querySelectorAll(".menu"))if(other!==menu)other.open=false;});
  menu.addEventListener("click",e=>{if(e.target.closest("button"))menu.open=false;});
  menu.addEventListener("keydown",e=>{if(e.key==="Escape"&&menu.open){e.stopPropagation();menu.open=false;menu.querySelector("summary").focus();}});
}
document.addEventListener("click",e=>{if(!e.target.closest(".menu"))closeMenus();});
function setSearching(on){$("workspace").classList.toggle("searching",on);$("open-search").setAttribute("aria-expanded",String(on));}
$("open-search").onclick=()=>{const on=!$("settings-panel").hidden||!$("workspace").classList.contains("searching");if(!$("settings-panel").hidden)setSettings(false);setSearching(on);if(on){scrollTo(0,0);$("search").focus();}};
addEventListener("scroll",()=>document.body.classList.toggle("scrolled",scrollY>40),{passive:true});

// Screening room: the player fills the window, fades its controls while a film runs, and docks to keep browsing.
let idleTimer=null,playerOpener=null;
function wakePlayer(){const card=$("player-card");card.classList.remove("idle");clearTimeout(idleTimer);idleTimer=setTimeout(()=>{if(!$("video").paused&&!$("video").hidden&&!$("playback-options").open&&!card.classList.contains("audio-mode")&&!card.classList.contains("docked"))card.classList.add("idle");},2800);}
function syncPlayer(){const card=$("player-card"),full=!card.hidden&&!card.classList.contains("docked");document.body.classList.toggle("screening",full);for(const node of [document.querySelector(".masthead"),document.querySelector(".site-nav"),document.querySelector("footer"),...[...$("workspace").children].filter(n=>n!==card)])node.inert=full;wakePlayer();}
function dockPlayer(on){$("player-card").classList.toggle("docked",on);$("dock-player").textContent=on?"Expand":"Keep browsing";syncPlayer();}
function showPlayer(keepDocked=false){const card=$("player-card"),opening=card.hidden;if(opening)playerOpener=document.activeElement;card.hidden=false;if(opening||!keepDocked)dockPlayer(false);else syncPlayer();if(opening)$("dock-player").focus({preventScroll:true});}
function hidePlayer(){const card=$("player-card"),was=!card.hidden;card.hidden=true;dockPlayer(false);if(was&&playerOpener?.isConnected)playerOpener.focus({preventScroll:true});playerOpener=null;}
$("dock-player").onclick=()=>dockPlayer(!$("player-card").classList.contains("docked"));
for(const type of ["pointermove","pointerdown","keydown","focusin"])$("player-card").addEventListener(type,wakePlayer);
for(const type of ["play","pause"])$("video").addEventListener(type,wakePlayer);
document.addEventListener("keydown",e=>{if(e.key!=="Escape"||document.fullscreenElement||!document.body.classList.contains("screening"))return;if($("playback-options").open)$("playback-options").open=false;else dockPlayer(true);});

// First scan. The server scans on start, so usually this joins a scan already under way.
let scanWatch=null;
const scanStatus=()=>api("/api/admin/scan/status");
function scanLibrary(start=true){
  if(!user?.admin)return Promise.resolve();
  return scanWatch||=watchScan(start).finally(()=>{scanWatch=null;$("scan").disabled=false;});
}
async function watchScan(start){
  const epoch=sessionEpoch;$("scan").disabled=true;let state=await scanStatus(),posted=null,done=false,failure=null;if(epoch!==sessionEpoch)return;
  if(start&&!state.running){posted=api("/api/admin/scan",{method:"POST"}).catch(e=>{failure=e;}).finally(()=>{done=true;});state={...state,running:true,found:0};}
  for(let wait=200;posted?!done:state.running;wait=600){renderFirstScan("scanning",state);if(!$("settings-panel").hidden)status("Scanning. "+foundLabel(state.found)+".",true);
    await Promise.race([new Promise(r=>setTimeout(r,wait)),...(posted?[posted]:[])]);if(epoch!==sessionEpoch||!user)return;state=await scanStatus();if(epoch!==sessionEpoch||!user)return;}
  if(failure&&!state.last_error)throw failure;
  const chosen=$("library-filter").value;await Promise.all([loadLibraries(),detectGroups()]);if(epoch!==sessionEpoch||!user)return;$("library-filter").value=chosen;await loadLibrary();if(epoch!==sessionEpoch||!user)return;await loadAccounts();if(epoch!==sessionEpoch||!user)return;
  if(state.last_error)status("The scan stopped because a media folder could not be read. Your existing library is unchanged.");
  else status("Scan finished. "+foundLabel(state.last_count||0)+".");
}
const foundLabel=n=>n===1?"1 title found":Number(n||0).toLocaleString()+" titles found";
async function showFirstScan(){
  const epoch=sessionEpoch,state=await scanStatus();if(epoch!==sessionEpoch||!user||!homeShelfActive||total)return;
  if(state.running){renderFirstScan("scanning",state);void scanLibrary(false).catch(e=>status(e.message));}
  else renderFirstScan(state.last_error?"error":state.last_finished?"empty":"ready",state);
}
function renderFirstScan(kind,state={}){
  const root=$("first-scan");if(!homeShelfActive||total){root.hidden=true;return;}
  root.hidden=false;const names=libraries.map(lib=>lib.name).join(", ")||"your library";
  const copy={
    ready:["Scan your library","Hambone reads the folder you chose and builds your library from it. Your files are never moved or changed."],
    scanning:["Building your library","Looking through "+names+". You can leave this page; the scan keeps going."],
    empty:["No media found","Hambone looked in "+names+" and found no videos, music or photos it can use."],
    error:["That folder could not be read","Hambone could not open every folder in your library, so nothing was changed."],
  }[kind];
  if($("first-scan-title").textContent!==copy[0])$("first-scan-title").textContent=copy[0];$("first-scan-lead").textContent=copy[1];
  $("first-scan-progress").hidden=kind!=="scanning";$("first-scan-count").textContent=kind==="scanning"?foundLabel(state.found)+" so far":"";
  const help={empty:["If your media is somewhere else, right-click the Hambone icon near the Windows clock and choose Add library folder.","Hambone finds common video, music and photo files, such as MP4, MKV, MP3, FLAC and JPG."],error:["If the folder is on an external or network drive, check that it is connected.","If you moved or renamed the folder, put it back or restore its name, then scan again."]}[kind]||[];
  $("first-scan-help").hidden=!help.length;$("first-scan-help").replaceChildren(...help.map(text=>el("li","",text)));
  const actions=$("first-scan-actions");if(kind==="scanning")actions.replaceChildren();
  else if(actions.dataset.kind!==kind||!actions.childElementCount)actions.replaceChildren(makeButton(kind==="ready"?"Scan now":"Scan again",()=>scanLibrary()));
  actions.dataset.kind=kind;
}
// The Windows setup window opens this address once, right after the first account is created.
if(location.hash==="#welcome"){$("login-title").textContent="Your cinema is ready.";$("login-lead").textContent="Sign in with the account you just created. Hambone is already scanning your media.";history.replaceState(null,"",location.pathname);}
(async()=>{try{const h=await api("/api/health");$("health").textContent="ONLINE · v"+h.version;}catch{$("health").textContent="UNAVAILABLE";$("health").dataset.offline="true";}try{await showDashboard(await api("/api/auth/me"));}catch{loggedOut();}})();
