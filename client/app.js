"use strict";
const $=id=>document.getElementById(id);
let user=null,offset=0,total=0,active=null,playing=false,saveTimer=null,transcoded=false,transcodeStart=0,capabilities=null;
let queue=[],queuePosition=-1,hlsCapabilities=null,hlsJob=null,hlsPlayer=null,playEpoch=0,libraryEpoch=0,sessionEpoch=0,selection=[],libraries=[],genres=[],artworkTimer=null,view="home",detailItem=null,heroItem=null;
let fastState=null,downloadCaps=null,airplayAvailable=false,chapterMediaId=null,chapterItems=[];
let toneSourceId=null,toneSourceDuration=null,toneActive=false,toneSuppressed=false,toneHeight=720;
let queueCanonical=[],shuffleQueue=false,repeatMode="off",slideshowRunning=false,slideshowTimer=null;
const limit=24;let groupsAvailable=false,facet="",group=null;const facetNames={series:"Series",artist:"Artists",album:"Albums",photo_album:"Photo albums",genre:"Genres",duplicates:"Possible duplicates"};
const status=msg=>{$("status").textContent=msg;};
const playerStatus=msg=>{$("player-status").textContent=msg;};
async function api(path, options={}){
  if(!path.startsWith("/api/"))throw Error("Invalid local API request");
  const response=await fetch(path,{...options,cache:"no-store",credentials:"same-origin",headers:{"Content-Type":"application/json",...options.headers}});
  if(!response.ok){let message="Request failed ("+response.status+")";try{message=(await response.json()).error||message;}catch{}
    if(response.status===401&&user&&path!=="/api/auth/logout")signedOut("Your session has expired. Sign in again.");
    throw Error(message);
  }
  if(response.status===204||response.status===201)return null;
  return response.json();
}
const run=fn=>async(...args)=>{try{await fn(...args);}catch(e){status(e.message);playerStatus(e.message);}};
function button(text,fn){const b=document.createElement("button");b.type="button";b.textContent=text;b.onclick=run(fn);return b;}
function textEl(tag,text,className){const el=document.createElement(tag);el.textContent=text??"";if(className)el.className=className;return el;}
function signedOut(message=""){
  sessionEpoch++;libraryEpoch++;playEpoch++;downloadCaps=null;airplayAvailable=false;clearChapters();$("airplay-panel").hidden=true;$("detail-download").hidden=true;clearQueue();fastState=null;playing=false;user=null;active=null;queue=[];queuePosition=-1;selection=[];libraries=[];genres=[];clearTimeout(artworkTimer);$("artwork-link").hidden=true;for(const id of ["rows-list","artwork-list"])$(id).replaceChildren();for(const id of ["artwork-movies","artwork-shows","artwork-line"])$(id).textContent="";groupsAvailable=false;facet="";group=null;$("facet-label").hidden=true;$("group-navigation").hidden=true;$("group-title").textContent="";$("subheading").textContent="";$("detail-start").onclick=null;$("photo").alt="";hlsJob=null;if(hlsPlayer){hlsPlayer.destroy();hlsPlayer=null;}clearVideo($("video"));$("photo").removeAttribute("src");hidePlayer();$("media").replaceChildren();$("shelves").replaceChildren();$("hero-image").replaceChildren();$("hero-title").textContent="";$("hero-summary").textContent="";$("hero-meta").textContent="";$("hero").hidden=true;heroItem=null;detailItem=null;if($("detail").open)$("detail").close();$("detail-art").replaceChildren();$("detail-backdrop").replaceChildren();$("detail-credits").replaceChildren();$("detail-title").textContent="";$("detail-summary").textContent="";$("detail-meta").textContent="";$("search-form").hidden=true;$("collection-list").replaceChildren();$("selection").replaceChildren();$("library").replaceChildren(new Option("All libraries",""));$("kind-filter").value="";$("sort-filter").value="";$("facet-filter").value="";$("identity").textContent="";$("search").value="";$("collection-name").value="";$("audio-stream").replaceChildren(new Option("Default",""));delete $("audio-stream").dataset.media;$("playing-title").textContent="";$("status").textContent="";$("player-status").textContent="";$("playback-mode").textContent="";$("dashboard").hidden=true;$("tabs").hidden=true;$("menu-you").open=false;$("logout").hidden=true;$("open-search").hidden=true;$("first-scan").hidden=true;$("login").hidden=false;$("login-status").textContent=message;$("password").value="";
}
async function showDashboard(profile){
  const epoch=++sessionEpoch;user=profile;$("identity").textContent=profile.username;$("login").hidden=true;$("dashboard").hidden=false;$("tabs").hidden=false;$("logout").hidden=false;$("open-search").hidden=false;
  const [caps,hcaps,libs]=await Promise.all([api("/api/transcode/capabilities").catch(()=>null),api("/api/hls/capabilities").catch(()=>null),api("/api/libraries")]);
  if(epoch!==sessionEpoch||!user)return;
  capabilities=caps;hlsCapabilities=hcaps;libraries=libs;$("artwork-link").hidden=!profile.admin;$("library").replaceChildren(new Option("All libraries",""));for(const lib of libs)$("library").append(new Option(lib.name,lib.id));await Promise.all([detectGroups(),loadDownloads()]);if(epoch!==sessionEpoch)return;await switchView("home");
}
async function detectGroups(){const epoch=sessionEpoch,duplicates=$("facet-filter").querySelector('option[value="duplicates"]');$("facet-label").hidden=true;duplicates.hidden=true;duplicates.disabled=true;const [series,dupes]=await Promise.all([api("/api/groups?facet=series&limit=1").catch(()=>null),api("/api/groups?facet=duplicates&limit=1").catch(()=>null)]);if(epoch!==sessionEpoch||!user)return;groupsAvailable=!!series;$("facet-label").hidden=!groupsAvailable;duplicates.hidden=!groupsAvailable||!dupes;duplicates.disabled=duplicates.hidden;}
function mediaKind(item){const kind={movie:"Movie",show:"Show",music:"Music",photo:"Photo"}[item.kind];if(kind)return kind;const c=item.content_type||"";return c.startsWith("video/")?item.metadata?.series?"Show":"Movie":c.startsWith("audio/")?"Music":"Photo";}
function metadataLine(item){const m=item.metadata||{};return [m.year,m.rating,m.runtime_minutes?m.runtime_minutes+" min":null,m.genre,m.series,m.season!=null?"Season "+m.season:null,m.episode!=null?"Episode "+m.episode:null,m.artist].filter(Boolean).join(" · ")||mediaKind(item);}
function posterInto(host,item,wide=false){
  host.replaceChildren(textEl("span",item.title||"Untitled","initial"));
  const img=document.createElement("img");img.alt="";img.loading="lazy";img.src="/api/media/"+item.id+(wide?"/backdrop":"/artwork");
  img.onerror=()=>{if(wide&&img.src.endsWith("/backdrop"))img.src="/api/media/"+item.id+"/artwork";else img.remove();};
  host.append(img);
}
function cardFor(item,wide=false,progress=null){
  const card=document.createElement("article");card.className="card";
  const art=button("",()=>showDetail(item));art.className="poster-button";art.setAttribute("aria-label","Details "+item.title);
  const poster=document.createElement("div");poster.className="poster";posterInto(poster,item,wide);
  if(item.favorite)poster.append(textEl("span","Favorite","fav-mark"));
  if(progress?.duration_ms>0&&progress.position_ms>0){const track=document.createElement("progress");track.className="progress-track";track.max=progress.duration_ms;track.value=Math.min(progress.position_ms,progress.duration_ms);track.setAttribute("aria-label","Watch progress");poster.append(track);}
  art.append(poster);
  card.append(art,textEl("h3",item.title,"card-title"),textEl("p",metadataLine(item),"detail"));return card;
}
function shelf(title,items,{wide=false,progresses={},more="library",empty=false}={}){
  if(!items.length&&!empty)return;
  const el=document.createElement("section");el.className="shelf";const head=document.createElement("div");head.className="shelf-header";head.append(textEl("h2",title),button("View all",()=>typeof more==="string"?switchView(more):openRow(more)));const track=document.createElement("div");track.className="shelf-track"+(wide?" resume":"");for(const item of items)track.append(cardFor(item,wide,progresses[item.id]));el.append(head,items.length?track:textEl("p","Nothing here yet.","hint"));$("shelves").append(el);
}
function showDetail(item){
  detailItem=item;posterInto($("detail-art"),item);posterInto($("detail-backdrop"),item,true);$("detail-title").textContent=item.title;$("detail-meta").textContent=metadataLine(item);$("detail-summary").textContent=item.metadata?.summary||item.metadata?.tagline||"Available in your private library.";$("detail-credits").replaceChildren();for(const [name,value] of [["Director",item.metadata?.director],["Cast",item.metadata?.cast],["Studio",item.metadata?.studio],["Album",item.metadata?.album]])if(value)$("detail-credits").append(textEl("p",name+": "+value,"hint"));
  $("detail-favorite").textContent=item.favorite?"Favorited":"Favorite";$("detail-favorite").setAttribute("aria-pressed",String(!!item.favorite));$("detail-add").textContent=selection.some(x=>x.id===item.id)?"In collection":"Add to collection";
  $("detail-play").textContent=item.content_type.startsWith("image/")?"View photo":"Play";$("detail-start").hidden=true;$("detail-download").hidden=!downloadCaps?.eligible;$("detail-download").disabled=!downloadFits(item);$("detail-download").title=downloadFits(item)?"":"This file exceeds the server’s download limit.";
  if(!$("detail").open)$("detail").showModal();
  if(!item.content_type.startsWith("image/"))void api("/api/media/"+item.id+"/progress").then(p=>{if(detailItem!==item||!$("detail").open||!p.position_ms||p.completed)return;$("detail-play").textContent="Resume";$("detail-start").hidden=false;$("detail-start").onclick=run(async()=>{await api("/api/media/"+item.id+"/progress",{method:"PUT",body:JSON.stringify({position_ms:0,duration_ms:p.duration_ms,completed:false})});$("detail").close();await play(item);});}).catch(()=>{});
}
$("close-detail").onclick=()=>{$("detail").close();};
$("detail-download").onclick=run(()=>detailItem&&downloadOriginal(detailItem));
$("detail-play").onclick=run(async()=>{if(detailItem){const item=detailItem;$("detail").close();await play(item);}});
$("detail-favorite").onclick=run(async()=>{const item=detailItem;if(!item)return;await api("/api/media/"+item.id+"/favorite",{method:"PUT",body:JSON.stringify({favorite:!item.favorite})});item.favorite=!item.favorite;if(detailItem===item){$("detail-favorite").textContent=item.favorite?"Favorited":"Favorite";$("detail-favorite").setAttribute("aria-pressed",String(item.favorite));}await loadCurrent();});
$("detail-add").onclick=()=>{const item=detailItem;if(item&&!selection.some(x=>x.id===item.id)){selection.push(item);$("detail-add").textContent="In collection";status(selection.length+" selected for a collection");}};
function hero(item){heroItem=item||null;$("hero").hidden=!item;if(!item)return;posterInto($("hero-image"),item,true);$("hero-title").textContent=item.title;$("hero-meta").textContent=metadataLine(item);$("hero-summary").textContent=item.metadata?.summary||"Ready to watch from your personal library.";}
$("hero-play").onclick=run(()=>heroItem&&play(heroItem));$("hero-detail").onclick=()=>heroItem&&showDetail(heroItem);
async function switchView(next,keepSearch=false){
  view=next||"home";offset=0;facet="";group=null;$("facet-filter").value="";groupNav();if(!keepSearch)$("search").value="";$("library").value="";$("kind-filter").value=view==="movies"?"movie":view==="shows"?"show":"";$("sort-filter").value=view==="recent"?"recent":"";for(const b of document.querySelectorAll("[data-view]")){if(b.dataset.view===view)b.setAttribute("aria-current","page");else b.removeAttribute("aria-current");}
  const names={home:"Home",movies:"Movies",shows:"Shows",library:"All media",continue:"Continue watching",favorites:"Favorites",collections:"Collections",recent:"Recently added",rows:"Home rows",artwork:"Posters & details"};
  $("heading").textContent=names[view]||"Library";$("subheading").textContent=view==="library"?"Browse your entire collection.":"";
  clearTimeout(artworkTimer);const coll=["collections","rows","artwork"].includes(view),home=view==="home";$("menu-you").open=false;$("menu-you").classList.toggle("current",["continue","favorites","collections","rows","artwork"].includes(view));$("open-search").hidden=!home&&!coll;showSearch(!home&&!coll);$("first-scan").hidden=true;scrollTo(0,0);$("intro").hidden=home;$("hero").hidden=true;$("shelves").replaceChildren();$("browse-tools").hidden=coll||home;$("media").hidden=coll||home;$("pages").hidden=coll||home;$("collections-panel").hidden=view!=="collections";$("rows-panel").hidden=view!=="rows";$("artwork-panel").hidden=view!=="artwork";
  if(coll){libraryEpoch++;status("");if(view==="collections")renderSelection();await loadCurrent();}else await loadCurrent();
}
async function loadCurrent(){if(view==="home")return loadHome();if(view==="collections")return loadCollections();if(view==="rows")return loadRows();if(view==="artwork")return loadArtwork();return loadLibrary();}
async function loadHome(){
  const epoch=++libraryEpoch;status("Loading your library…");
  const [all,chosen]=await Promise.all([api("/api/media?limit=48&offset=0"),api("/api/home"),loadGenres()]);if(epoch!==libraryEpoch||!user||view!=="home")return;
  const pages=await Promise.all(chosen.rows.map(row=>api("/api/media?"+new URLSearchParams({limit:"20",offset:"0",...rowQuery(row)})).catch(()=>({items:[]}))));
  const progresses=await Promise.all(chosen.rows.map(async(row,i)=>row.show==="continue"?Object.fromEntries(await Promise.all(pages[i].items.map(async item=>[item.id,await api("/api/media/"+item.id+"/progress").catch(()=>null)]))):{}));if(epoch!==libraryEpoch||!user||view!=="home")return;
  $("shelves").replaceChildren();$("media").replaceChildren();status("");
  const candidates=all.items,video=candidates.filter(item=>item.content_type.startsWith("video/"));const score=item=>{const m=item.metadata||{};return (m.summary?5:0)+(m.tagline?3:0)+(m.year?2:0)+(m.genre?1:0)+(m.runtime_minutes?1:0);};hero(video.reduce((best,item)=>!best||score(item)>score(best)?item:best,null)||candidates[0]||null);
  if(all.total){chosen.rows.forEach((row,i)=>shelf(rowTitle(row),pages[i].items,{wide:row.show==="continue",progresses:progresses[i],more:row,empty:chosen.custom}));
    const change=button("Change these rows",()=>switchView("rows"));change.className="change-rows";$("shelves").append(change);}
  $("first-scan").hidden=true;if(!all.total){if(user.admin)await showFirstScan();else status("Nothing here yet. Ask whoever runs this server to add media.");}
}
// Home rows: three per account, each a choice of what to show and in what order.
const rowSources={all:"All media",continue:"Continue watching",movies:"Movies",shows:"TV shows",music:"Music",photos:"Photos",favorites:"Favorites"};
const rowSorts={newest:"Recently added",title:"Title A–Z","title-desc":"Title Z–A",year:"Newest release","year-old":"Oldest release",random:"Shuffled"};
function rowSource(row){return row.show==="library"?libraries.find(l=>l.id===row.library)?.name||"Library":row.show==="genre"?genres.find(g=>g.key===row.genre)?.title||"Genre":rowSources[row.show]||"";}
function rowTitle(row){return row.show==="continue"?"Continue watching":row.show==="all"&&row.sort==="newest"?"Recently added":rowSource(row)+" · "+rowSorts[row.sort].toLowerCase().replace(/ a–z| z–a/,m=>m.toUpperCase());}
function rowQuery(row){return {sort:row.sort,...({movies:{kind:"movie"},shows:{kind:"show"},music:{kind:"music"},photos:{kind:"photo"},favorites:{view:"favorites"},continue:{view:"continue"},library:{library:String(row.library)},genre:{facet:"genre",group:row.genre}}[row.show]||{})};}
async function loadGenres(){const epoch=sessionEpoch,page=await api("/api/groups?facet=genre&limit=100").catch(()=>({items:[]}));if(epoch===sessionEpoch&&user)genres=page.items;}
async function openRow(row){
  if(row.show==="all"&&row.sort==="newest")return switchView("recent");
  const sort=row.sort==="random"?"title":row.sort,named={movies:"movies",shows:"shows",favorites:"favorites",continue:"continue"}[row.show];
  await switchView(named||"library");if(named==="continue")return;
  if(row.show==="genre"){facet="genre";$("facet-filter").value=facet;group={key:row.genre,title:rowSource(row)};$("group-sort").value=sort;groupNav();return loadLibrary();}
  if(row.show==="library")$("library").value=String(row.library);
  if(row.show==="music"||row.show==="photos")$("kind-filter").value=row.show==="music"?"music":"photo";
  $("sort-filter").value={newest:"recent",title:""}[sort]??sort;await loadLibrary();
}
async function loadRows(){
  const [current]=await Promise.all([api("/api/home"),loadGenres()]);if(!user||view!=="rows")return;
  $("rows-list").replaceChildren(...current.rows.map((row,i)=>{
    const box=document.createElement("fieldset"),show=document.createElement("select"),sort=document.createElement("select"),a=textEl("label","Show"),b=textEl("label","Sorted by");box.className="home-row";box.append(textEl("legend","Row "+(i+1)));
    for(const [value,name] of Object.entries(rowSources))show.append(new Option(name,value));
    const more=(name,items)=>{if(!items.length)return;const g=document.createElement("optgroup");g.label=name;for(const [value,text] of items)g.append(new Option(text,value));show.append(g);};
    more("Libraries",libraries.map(l=>["library:"+l.id,l.name]));more("Genres",genres.map(g=>["genre:"+g.key,g.title]));
    for(const [value,name] of Object.entries(rowSorts))sort.append(new Option(name,value));
    show.value=row.show==="library"?"library:"+row.library:row.show==="genre"?"genre:"+row.genre:row.show;if(!show.value)show.value="all";sort.value=row.sort;
    a.append(show);b.append(sort);box.append(a,b);return box;}));
  $("rows-reset").hidden=!current.custom;
}
$("rows-form").onsubmit=run(async e=>{e.preventDefault();
  const rows=[...$("rows-list").querySelectorAll(".home-row")].map(box=>{const [show,sort]=[...box.querySelectorAll("select")].map(x=>x.value),[kind,id]=show.split(":");return {show:kind,sort,...(kind==="library"?{library:Number(id)}:kind==="genre"?{genre:id}:{})};});
  await api("/api/home",{method:"PUT",body:JSON.stringify({rows})});await switchView("home");});
$("rows-reset").onclick=run(async()=>{await api("/api/home",{method:"DELETE"});await switchView("home");});

// Posters & details: the server downloads by itself; this page follows it.
async function loadArtwork(state=null){
  clearTimeout(artworkTimer);const epoch=sessionEpoch;state=state||await api("/api/admin/metadata/status");if(epoch!==sessionEpoch||!user||view!=="artwork")return;
  const {job,movies,shows}=state,n=x=>Number(x).toLocaleString(),waiting=movies.waiting+shows.waiting,attention=movies.attention+shows.attention,episodes=n(shows.done)+" of "+n(shows.total)+(shows.total===1?" TV episode done":" TV episodes done");
  $("artwork-movies").textContent=movies.total||!shows.total?n(movies.done)+" of "+n(movies.total)+(movies.total===1?" movie done":" movies done"):episodes;$("artwork-shows").textContent=movies.total&&shows.total?episodes:"";
  $("artwork-bar").max=Math.max(1,movies.total+shows.total);$("artwork-bar").value=movies.done+shows.done;
  const left=waiting?n(waiting)+" still to download":"",line=!state.enabled?"To download posters, add your free TMDB key under Posters & details in the browser on your PC.":job.stopping?"Stopping after this title.":job.running?(job.current?"Downloading "+job.current+". ":"Starting. ")+left:job.error||(waiting?left+".":attention?"Finished. "+n(attention)+(attention===1?" title needs":" titles need")+" your help.":movies.total+shows.total?"Everything is up to date.":"No movies or TV episodes have been scanned yet.");
  if($("artwork-line").textContent!==line)$("artwork-line").textContent=line;
  $("artwork-start").hidden=!state.enabled||job.running||!waiting;$("artwork-stop").hidden=!job.running;$("artwork-stop").disabled=job.stopping;$("artwork-retry").hidden=!state.enabled||job.running||!attention;
  $("artwork-attention").hidden=!state.enabled||!attention;$("artwork-attention-title").textContent=n(attention)+(attention===1?" title needs":" titles need")+" your help";
  $("artwork-list").replaceChildren(...state.attention.map(item=>{const row=document.createElement("div");row.className="collection";row.append(textEl("strong",item.title),textEl("p",item.reason,"hint"));return row;}));
  artworkTimer=setTimeout(()=>void loadArtwork().catch(e=>status(e.message)),job.running?1200:5000);
}
const artworkJob=(action,body={})=>run(async()=>loadArtwork(await api("/api/admin/metadata/"+action,{method:"POST",body:JSON.stringify(body)})));
$("artwork-start").onclick=artworkJob("start");$("artwork-stop").onclick=artworkJob("stop");$("artwork-retry").onclick=artworkJob("start",{retry:true});
async function loadLibrary(){
  if(facet&&!group)return loadGroups();
  const epoch=++libraryEpoch,picked=$("sort-filter").value,apiView=["favorites","continue"].includes(view)?view:picked==="recent"?"recent":"",kind=$("kind-filter").value,params=new URLSearchParams({limit:String(limit),offset:String(offset),q:$("search").value,view:apiView,...(facet&&group?{facet,group:group.key,sort:$("group-sort").value}:{...(kind?{kind}:{}),...(picked?{sort:picked==="recent"?"newest":picked}:{})}),...($("library").value?{library:$("library").value}:{})});
  status("Loading your library…");const data=await api("/api/media?"+params);if(epoch!==libraryEpoch||!user)return;total=data.total;$("media").replaceChildren();
  const items=data.items;
  const progressPairs=view==="continue"?await Promise.all(items.map(async i=>[i.id,await api("/api/media/"+i.id+"/progress").catch(()=>null)])):[];
  if(epoch!==libraryEpoch||!user)return;
  const progress=Object.fromEntries(progressPairs);for(const item of items)$("media").append(cardFor(item,view==="continue",progress[item.id]));
  if(group)$("subheading").textContent=facet==="duplicates"?"Possible duplicate candidates · "+group.title+" · files unchanged":facetNames[facet]+" · "+group.title;status(items.length?"":data.total?"No matching titles on this page.":"Nothing here just yet.");if(!items.length){const empty=document.createElement("div");empty.className="empty-state";empty.append(textEl("h2",$("search").value?"No matching titles":"Nothing here yet"),textEl("p","Try a different search or letter, or reset your filters."),button("Reset filters",()=>switchView("library")));$("media").append(empty);}$("page").textContent=total?(offset+1)+"–"+Math.min(offset+limit,total)+" of "+total:"0 items";$("prev").disabled=offset===0;$("next").disabled=offset+limit>=total;
}
function groupNav(){const on=!!facet;$("group-navigation").hidden=!on;$("group-title").textContent=group?group.title:facetNames[facet]||"";$("group-back").hidden=!group;$("group-play").hidden=!group||facet==="duplicates";$("group-play").textContent=facet==="photo_album"?"View album":facet==="album"?"Play album":facet==="artist"?"Play artist":"Play group";$("group-sort-label").hidden=!group;$("kind-filter").disabled=on;$("sort-filter").disabled=on;}
async function loadGroups(){const epoch=++libraryEpoch,params=new URLSearchParams({facet,limit:String(limit),offset:String(offset),q:$("search").value,...($("library").value?{library:$("library").value}:{})});groupNav();status("Loading groups…");const data=await api("/api/groups?"+params);if(epoch!==libraryEpoch||!user)return;total=data.total;const host=$("media");host.replaceChildren();$("subheading").textContent=facet==="duplicates"?"Possible matches based on title metadata, not byte-identical files. Nothing is removed.":"Explore "+facetNames[facet].toLowerCase()+" in your library.";
  for(const item of data.items){const card=document.createElement("article");card.className="card group-card";const art=button("",async()=>{group=item;offset=0;$("search").value="";$("group-sort").value=facet==="series"?"episode":facet==="photo_album"?"filename":"title";groupNav();await loadLibrary();});art.className="poster-button";art.setAttribute("aria-label","Open "+item.title);const poster=document.createElement("div");poster.className="poster";posterInto(poster,{id:item.artwork_id,title:item.title});art.append(poster);card.append(art,textEl("h3",item.title,"card-title"),textEl("p",item.count+(facet==="duplicates"?" candidates":" titles")+(item.subtitle?" · "+item.subtitle:""),"detail"));host.append(card);}
  if(!data.items.length){const empty=document.createElement("div");empty.className="empty-state";empty.append(textEl("h2","No groups yet"),textEl("p","Try another filter or ask your server administrator to scan media with metadata."),button("Browse titles",()=>switchView("library")));host.append(empty);}
  status(total?total+" groups":"");$("page").textContent=total?(offset+1)+"–"+Math.min(offset+limit,total)+" of "+total:"0 groups";$("prev").disabled=offset===0;$("next").disabled=offset+limit>=total;
}
$("facet-filter").onchange=run(async()=>{facet=$("facet-filter").value;group=null;offset=0;groupNav();await loadLibrary();});
$("group-back").onclick=run(async()=>{group=null;offset=0;$("search").value="";groupNav();await loadGroups();});
$("group-sort").onchange=run(async()=>{offset=0;await loadLibrary();});
$("group-play").onclick=run(async()=>{const b=$("group-play");b.disabled=true;try{await playCurrentGroup();}finally{b.disabled=false;}});
function renderSelection(){
  $("selection").replaceChildren();for(const item of selection){const row=document.createElement("div");row.append(textEl("span",item.title||"Item "+item.id),button("Remove",()=>{selection=selection.filter(x=>x.id!==item.id);renderSelection();}));const i=selection.indexOf(item);for(const [name,delta] of [["Move up",-1],["Move down",1]]){const b=button(name,()=>{[selection[i+delta],selection[i]]=[selection[i],selection[i+delta]];renderSelection();});b.disabled=i+delta<0||i+delta>=selection.length;row.append(b);}$("selection").append(row);}
}
async function loadCollections(){
  const epoch=sessionEpoch;const rows=await api("/api/collections");if(epoch!==sessionEpoch||view!=="collections"||!user)return;
  $("collection-list").replaceChildren();for(const c of rows){const row=document.createElement("div");row.className="collection";row.append(textEl("strong",c.name+" · "+c.media_ids.length+" items"),button("Play all",async()=>{const list=await Promise.all(c.media_ids.map(id=>api("/api/media/"+id).catch(()=>null)));if(epoch!==sessionEpoch)return;if(list.some(Boolean))await startQueue(list.filter(Boolean));else status("No accessible titles.");}),button("Edit",async()=>{const list=await Promise.all(c.media_ids.map(id=>api("/api/media/"+id).catch(()=>null)));if(epoch!==sessionEpoch)return;selection=list.filter(Boolean);$("collection-name").value=c.name;renderSelection();}),button("Delete",async()=>{if(!confirm("Delete collection? Media files stay untouched."))return;await api("/api/collections/"+c.id,{method:"DELETE"});await loadCollections();}));$("collection-list").append(row);}
}
// Browsers that need a tap before sound leave the title paused, ready to start.
function startPlayback(video){video.play().catch(e=>{if(e.name==="NotAllowedError")playerStatus("Press play to start.");});}
let playerOpener=null,idleTimer=null;
const behindPlayer=()=>[$("dashboard"),document.querySelector(".top")];
function wakePlayer(){const card=$("player-card");card.classList.remove("idle");clearTimeout(idleTimer);idleTimer=setTimeout(()=>{if(!$("video").paused&&!card.classList.contains("audio-mode")&&!$("playback-options").open)card.classList.add("idle");},2800);}
function showPlayer(){const card=$("player-card"),opening=card.hidden;card.hidden=false;if(!opening)return;playerOpener=document.activeElement;for(const el of behindPlayer())el.inert=true;document.body.classList.add("screening");card.scrollTop=0;$("close-player").focus({preventScroll:true});wakePlayer();}
function hidePlayer(){const card=$("player-card"),was=!card.hidden;card.hidden=true;clearTimeout(idleTimer);for(const el of behindPlayer())el.inert=false;document.body.classList.remove("screening");if(was&&playerOpener?.isConnected)playerOpener.focus({preventScroll:true});playerOpener=null;}
for(const type of ["pointermove","pointerdown","keydown","focusin"])$("player-card").addEventListener(type,wakePlayer);
for(const type of ["play","pause"])$("video").addEventListener(type,wakePlayer);
function showSearch(on,focus=false){$("search-form").hidden=!on;$("open-search").setAttribute("aria-expanded",String(on));if(on&&focus)$("search").focus();}
$("open-search").onclick=()=>showSearch($("search-form").hidden,true);
document.addEventListener("click",e=>{if(!$("menu-you").contains(e.target))$("menu-you").open=false;});
document.addEventListener("keydown",e=>{if(e.key==="Escape"&&$("menu-you").open){$("menu-you").open=false;$("menu-you").querySelector("summary").focus();}});

// First scan. The server scans on start, so usually this joins a scan already under way.
let scanWatch=null;
const foundLabel=n=>n===1?"1 title found":Number(n||0).toLocaleString()+" titles found";
function renderFirstScan(kind,state={}){
  if(view!=="home")return;
  const [title,lead,action]={
    ready:["Scan your library","Hambone reads the media folders on your server. Your files are never moved or changed.","Scan now"],
    scanning:["Building your library","You can leave this page; the scan keeps going on your server.",""],
    empty:["No media found","Hambone found no videos, music or photos in your folders. To add another folder, use the Hambone icon near the clock on your PC.","Scan again"],
    error:["A folder could not be read","Check that the drive with your media is connected to the server, then scan again. Nothing was changed.","Scan again"],
  }[kind];
  $("first-scan").hidden=false;if($("first-scan-title").textContent!==title)$("first-scan-title").textContent=title;$("first-scan-lead").textContent=lead;
  $("first-scan-progress").hidden=kind!=="scanning";$("first-scan-count").textContent=kind==="scanning"?foundLabel(state.found)+" so far":"";
  $("first-scan-start").hidden=!action;$("first-scan-start").textContent=action;
}
async function showFirstScan(){
  const epoch=sessionEpoch,state=await api("/api/admin/scan/status");if(epoch!==sessionEpoch||!user||view!=="home")return;
  if(state.running)void watchScan(false).catch(e=>status(e.message));
  else renderFirstScan(state.last_error?"error":state.last_finished?"empty":"ready",state);
}
function watchScan(start){return scanWatch||=followScan(start).finally(()=>{scanWatch=null;});}
async function followScan(start){
  const epoch=sessionEpoch;let state={found:0},posted=null,done=false,failure=null;
  if(start)posted=api("/api/admin/scan",{method:"POST"}).catch(e=>{failure=e;}).finally(()=>{done=true;});else state=await api("/api/admin/scan/status");
  for(let wait=200;posted?!done:state.running;wait=800){
    renderFirstScan("scanning",state);await Promise.race([new Promise(r=>setTimeout(r,wait)),...(posted?[posted]:[])]);
    if(epoch!==sessionEpoch||!user)return;state=await api("/api/admin/scan/status");if(epoch!==sessionEpoch||!user)return;
  }
  if(failure&&!state.last_error)throw failure;
  await detectGroups();if(epoch===sessionEpoch&&user&&view==="home")await loadHome();
}
$("first-scan-start").onclick=run(()=>watchScan(true));
async function closePlayer(){const saved=saveProgress().catch(()=>{});playing=false;const cancelled=cancelHls(),epoch=playEpoch;clearVideo($("video"));active=null;clearQueue();clearChapters();$("airplay-panel").hidden=true;$("photo").removeAttribute("src");hidePlayer();await Promise.all([saved,cancelled]);if(epoch!==playEpoch)return;}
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
  label.hidden=tracks.length<2;if(tracks.length>=2)$("playback-options").open=true;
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
async function loadDownloads(){const epoch=sessionEpoch,caps=await api("/api/downloads/capabilities").catch(()=>null);if(epoch!==sessionEpoch||!user)return;downloadCaps=caps;}
function updateAirPlay(){const video=$("video"),native=typeof video.webkitShowPlaybackTargetPicker==="function";const direct=!transcoded&&!hlsJob,nativeHls=!!hlsJob&&!hlsPlayer;$("airplay-panel").hidden=!(native&&airplayAvailable&&active&&!active.content_type.startsWith("image/")&&(direct||nativeHls)&&(video.currentSrc||video.getAttribute("src"))); }
$("video").addEventListener("webkitplaybacktargetavailabilitychanged",e=>{airplayAvailable=e.availability==="available";updateAirPlay();});
$("video").addEventListener("loadedmetadata",updateAirPlay);
$("video").addEventListener("emptied",updateAirPlay);
$("airplay").onclick=run(()=>{if($("airplay-panel").hidden)return;try{$("video").webkitShowPlaybackTargetPicker();}catch{playerStatus("AirPlay is unavailable for this media or receiver.");}});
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
  playerStatus("");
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
    if(!native&&mse){hlsPlayer=new Hls({enableWorker:false,startPosition:0});hlsPlayer.on(Hls.Events.ERROR,(_,info)=>{if(info.fatal&&epoch===playEpoch){playerStatus("Fast stream could not play. Choose a different fixed quality or play original.");$("fast-start").disabled=false;}});hlsPlayer.loadSource(url);hlsPlayer.attachMedia(video);}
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
    toneSuppressed=false;updateToneControls();$("playback-mode").textContent="Fast stream stopped";playerStatus(e.message);
  }
}
$("fast-start").onclick=run(()=>fastHls());
$("fast-jump").onclick=run(async()=>{const value=$("fast-seek").valueAsNumber;if(!Number.isFinite(value)||value<0||!$("fast-seek").checkValidity())throw Error("Enter a valid source time.");await fastHls(Math.round(value*1000));});
$("fast-profile").onchange=run(async()=>{if(fastState)await fastHls(fastSourceTime());});
async function prepareHls(){
  const item=active,video=$("video");if(!item||!item.content_type.startsWith("video/"))return;toneSuppressed=true;updateToneControls();
  const mse=window.Hls?.isSupported(),native=video.canPlayType("application/vnd.apple.mpegurl");
  if(!mse&&!native){toneSuppressed=false;updateToneControls();throw Error("This browser cannot play adaptive HLS.");}
  playerStatus("");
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
    if(!native&&mse){
      hlsPlayer=new Hls({enableWorker:false,capLevelToPlayerSize:true});
      hlsPlayer.on(Hls.Events.MANIFEST_PARSED,()=>{if(epoch!==playEpoch)return;const q=$("quality");q.replaceChildren(new Option("Auto","-1"));hlsPlayer.levels.forEach((level,i)=>q.append(new Option(level.height+"p",String(i))));$("quality-label").hidden=false;});
      hlsPlayer.on(Hls.Events.ERROR,(_,info)=>{if(info.fatal&&epoch===playEpoch)playerStatus("Adaptive playback failed: "+info.type);});
      hlsPlayer.loadSource(url);hlsPlayer.attachMedia(video);
    }else{video.src=url;}
    $("playback-mode").textContent=native?"Adaptive HLS · Safari chooses quality automatically":"Adaptive HLS · 360p / 720p / 1080p prepared";updateChapterMode();
    if(saveTimer)clearInterval(saveTimer);saveTimer=setInterval(()=>saveProgress().catch(()=>{}),10000);
  }catch(e){if(epoch===playEpoch){const cancelled=cancelHls(),failureEpoch=playEpoch;await cancelled;if(failureEpoch!==playEpoch||active!==item)return;$("prepare-hls").hidden=false;$("fast-controls").hidden=!supportsFast(item);$("transcode").hidden=!capabilities?.configured;$("transcode-1080").hidden=!capabilities?.configured||!capabilities?.heights?.includes(1080);toneSuppressed=false;updateToneControls();$("playback-mode").textContent="Adaptive preparation stopped";throw e;}}
}
async function play(item,fromQueue=false,convert=false,height=720,toneMap=false,sourceStartMs=null){
  if(toneMap&&(!convert||!supportsTone(item)))throw Error("HDR-to-SDR conversion is not available for this source.");
  if(sourceStartMs!==null&&(!Number.isFinite(sourceStartMs)||sourceStartMs<0||toneSourceDuration!==null&&sourceStartMs>=toneSourceDuration))throw Error("Choose a source time before the end of this title.");
  clearSlideshowTimer();
  playerStatus("");
  const audioStream=convert&&$("audio-stream").dataset.media===String(item.id)?currentAudioStream():null;
  const saved=saveProgress().catch(()=>{});playing=false;
  const cancelled=cancelHls(),epoch=playEpoch,v=$("video");
  clearVideo(v);if(chapterMediaId!==item.id)clearChapters();active=item;transcoded=convert;toneActive=toneMap;toneSuppressed=false;if(toneMap)toneHeight=height;transcodeStart=0;updateChapterMode();
  await Promise.all([saved,cancelled]);if(epoch!==playEpoch||active!==item)return;
  if(!fromQueue)clearQueue();
  const progress=await api("/api/media/"+item.id+"/progress");if(epoch!==playEpoch||active!==item)return;
  $("playing-title").textContent=item.title;showPlayer();$("playback-options").open=convert;
  const image=item.content_type.startsWith("image/");$("photo").hidden=!image;v.hidden=image;
  clearSlideshowTimer();$("playback-options").hidden=image;const audio=item.content_type.startsWith("audio/");$("audio-cover").hidden=!audio;$("audio-cover").replaceChildren();$("player-card").classList.toggle("audio-mode",audio);$("player-card").classList.toggle("photo-mode",image);if(audio){const poster=document.createElement("div");poster.className="poster";posterInto(poster,item);$("audio-cover").append(poster);}
  updateQueueControls();
  $("direct").hidden=image; $("transcode").hidden=image||!capabilities?.configured;
  $("transcode-1080").hidden=!item.content_type.startsWith("video/")||!capabilities?.configured||!capabilities?.heights?.includes(1080);
  $("prepare-hls").hidden=!item.content_type.startsWith("video/")||!hlsCapabilities?.configured;$("fast-controls").hidden=!supportsFast(item);
  if(image){$("airplay-panel").hidden=true;$("audio-stream-label").hidden=true;$("photo").src="/api/media/"+item.id+"/stream";$("photo").alt=item.title;$("playback-mode").textContent=queuePosition>=0?"Original photo · "+(queuePosition+1)+" of "+queue.length:"Original photo";scheduleSlideshow();return;}
  if(!convert)void loadAudioChoices(item,epoch);else if(chapterMediaId!==item.id)void readChapters(item,epoch);
  $("photo").removeAttribute("src");if(convert)transcodeStart=sourceStartMs!==null?Math.round(sourceStartMs):progress.position_ms&&!progress.completed?progress.position_ms:0;if(toneMap)$("tone-map-seek").value=(transcodeStart/1000).toFixed(1);updateToneControls();
  $("playback-mode").textContent=toneMap?"HDR to SDR · CPU H.264/AAC · up to "+height+"p · source "+(transcodeStart/1000).toFixed(1)+" s":convert?"Converted H.264/AAC (up to "+height+"p · "+(capabilities?.video_codec||"CPU")+") · seeking limited; start at saved position":"Direct playback · original file";
  await loadSubtitles(item,v,transcodeStart,epoch);if(epoch!==playEpoch||active!==item)return;
  v.onloadedmetadata=()=>{if(epoch===playEpoch&&active===item){if(!convert&&progress.position_ms&&!progress.completed&&Number.isFinite(v.duration))v.currentTime=Math.min(progress.position_ms/1000,v.duration);playing=true;startPlayback(v);}};
  v.src="/api/media/"+item.id+(convert?"/transcode?start_ms="+transcodeStart+"&height="+height+(audioStream===null?"":"&audio_stream="+audioStream)+(toneMap?"&tone_map=true":""):"/stream");
  saveTimer=setInterval(()=>saveProgress().catch(()=>{}),10000);
}
function clearSlideshowTimer(){if(slideshowTimer!==null){clearTimeout(slideshowTimer);slideshowTimer=null;}}
function clearQueue(){clearSlideshowTimer();queue=[];queueCanonical=[];queuePosition=-1;shuffleQueue=false;repeatMode="off";slideshowRunning=false;$("queue-controls").hidden=true;$("queue-status").textContent="";$("audio-cover").replaceChildren();$("slideshow").setAttribute("aria-pressed","false");$("shuffle").setAttribute("aria-pressed","false");$("repeat-mode").value="off";}
function allPhotos(){return queue.length>1&&queue.every(item=>item.content_type.startsWith("image/"));}
function updateQueueControls(){const on=queuePosition>=0&&queue.length>0;$("queue-controls").hidden=!on;if(!on)return;$("queue-status").textContent="Queue · "+(queuePosition+1)+" of "+queue.length;$("prev-track").hidden=false;$("next-track").hidden=false;$("prev-track").disabled=queuePosition===0&&repeatMode!=="all";$("next-track").disabled=queuePosition===queue.length-1&&repeatMode!=="all";$("shuffle").disabled=queue.length<2;$("shuffle").textContent=shuffleQueue?"Shuffle on":"Shuffle off";$("shuffle").setAttribute("aria-pressed",String(shuffleQueue));$("repeat-mode").querySelector('option[value="one"]').disabled=allPhotos();if(allPhotos()&&repeatMode==="one")repeatMode="off";$("repeat-mode").value=repeatMode;$("slideshow").hidden=!allPhotos();$("slideshow").textContent=slideshowRunning?"Pause slideshow":"Start slideshow (3 s)";$("slideshow").setAttribute("aria-pressed",String(slideshowRunning));}
async function startQueue(items){clearQueue();queue=items.slice();queueCanonical=items.slice();queuePosition=0;await play(queue[0],true);}
async function playCurrentGroup(){if(!facet||!group)return;const selectedGroup=group,epoch=sessionEpoch,params={facet,group:group.key,sort:$("group-sort").value,q:$("search").value,...($("library").value?{library:$("library").value}:{})};let offset=0,list=[];
  for(;;){const result=await api("/api/media?"+new URLSearchParams({...params,limit:"100",offset:String(offset)}));if(epoch!==sessionEpoch||!user||group!==selectedGroup)return;if(result.total>500)throw Error("Filter this group to 500 titles or fewer before starting a queue.");list.push(...result.items);if(!result.items.length||list.length>=result.total)break;offset+=result.items.length;}
  if(!list.length)throw Error("No available titles in this group.");await startQueue(list);
}
function scheduleSlideshow(){clearSlideshowTimer();if(!slideshowRunning||!allPhotos()||!active?.content_type.startsWith("image/"))return;slideshowTimer=setTimeout(()=>{slideshowTimer=null;nextTrack(true).catch(e=>{slideshowRunning=false;updateQueueControls();playerStatus(e.message);});},3000);}
async function nextTrack(automatic=false){if(queuePosition<0)return;clearSlideshowTimer();if(automatic&&repeatMode==="one"&&!allPhotos()){const epoch=playEpoch,item=queue[queuePosition],tone=toneActive,height=toneHeight;playing=false;await api("/api/media/"+item.id+"/progress",{method:"PUT",body:JSON.stringify({position_ms:0,duration_ms:null,completed:false})});if(epoch===playEpoch&&queue[queuePosition]===item)await play(item,true,tone,height,tone,tone?0:null);return;}
  const next=queuePosition+1;if(next<queue.length)queuePosition=next;else if(repeatMode==="all")queuePosition=0;else{slideshowRunning=false;updateQueueControls();return;}await play(queue[queuePosition],true);
}
async function previousTrack(){if(queuePosition<0)return;clearSlideshowTimer();if(queuePosition>0)queuePosition--;else if(repeatMode==="all")queuePosition=queue.length-1;else return;await play(queue[queuePosition],true);}
function toggleShuffle(){if(queuePosition<0||queue.length<2)return;const current=queue[queuePosition];shuffleQueue=!shuffleQueue;
  if(shuffleQueue){const rest=queueCanonical.filter(item=>item.id!==current.id);for(let i=rest.length-1;i>0;i--){const j=Math.floor(Math.random()*(i+1));[rest[i],rest[j]]=[rest[j],rest[i]];}queue=[current,...rest];queuePosition=0;}else{queue=queueCanonical.slice();queuePosition=queue.findIndex(item=>item.id===current.id);}updateQueueControls();scheduleSlideshow();}
$("prev-track").onclick=run(previousTrack);$("shuffle").onclick=toggleShuffle;$("repeat-mode").onchange=()=>{repeatMode=$("repeat-mode").value;updateQueueControls();};$("slideshow").onclick=()=>{if(!allPhotos())return;slideshowRunning=!slideshowRunning;updateQueueControls();scheduleSlideshow();};
$("photo").addEventListener("error",()=>{if(active?.content_type.startsWith("image/")&&$("photo").getAttribute("src")==="/api/media/"+active.id+"/stream"){slideshowRunning=false;clearSlideshowTimer();updateQueueControls();playerStatus("This photo could not be opened. Try another title or original format.");}});
$("video").addEventListener("pause",()=>saveProgress().catch(()=>{}));
$("video").addEventListener("ended",()=>{const epoch=playEpoch;saveProgress().then(()=>{if(epoch===playEpoch)return nextTrack(true);}).catch(()=>{});});
$("video").addEventListener("error",()=>{if(active&&$("video").getAttribute("src")&&!active.content_type.startsWith("image/")){$("playback-options").open=true;if(toneActive)$("tone-map-note").textContent="SDR conversion could not play. No automatic fallback was selected.";playerStatus(toneActive?"HDR-to-SDR conversion could not play. Try original playback or check the configured CPU FFmpeg build.":fastState?"Fast stream could not play. Try another fixed quality or the original.":transcoded?"Conversion could not play. Check the configured FFmpeg build and server.":capabilities?.configured?"Direct playback failed. Try Convert for browser.":"Direct playback failed. Configure FFmpeg for conversion.");}});
$("transcode").onclick=run(()=>active&&play(active,queuePosition>=0,true,720,toneActive));
$("transcode-1080").onclick=run(()=>active&&play(active,queuePosition>=0,true,1080,toneActive));
$("prepare-hls").onclick=run(prepareHls);
$("cancel-hls").onclick=run(()=>active&&play(active,queuePosition>=0));
$("quality").onchange=()=>{if(hlsPlayer)hlsPlayer.currentLevel=Number($("quality").value);};
$("next-track").onclick=run(()=>nextTrack(false));

$("direct").onclick=run(()=>active&&play(active,queuePosition>=0));
$("close-player").onclick=run(closePlayer);
$("logout").onclick=run(async()=>{await closePlayer();try{await api("/api/auth/logout",{method:"POST"});signedOut("Signed out.");}catch(e){signedOut("Local screen cleared. Server could not confirm session revocation; reconnect and sign out again.");}});
$("login-form").onsubmit=async event=>{event.preventDefault();const password=$("password").value;$("password").value="";$("login-status").textContent="Connecting…";try{const result=await api("/api/auth/login",{method:"POST",body:JSON.stringify({username:$("username").value,password})});await showDashboard(result.user);}catch(e){signedOut(e.message);}};
for(const b of document.querySelectorAll("[data-view]"))b.onclick=run(()=>switchView(b.dataset.view));
$("search-form").onsubmit=run(async e=>{e.preventDefault();if(facet){offset=0;await loadLibrary();}else await switchView("library",true);});
for(const id of ["library","kind-filter","sort-filter"])$(id).onchange=run(async()=>{offset=0;await loadLibrary();});
$("prev").onclick=run(async()=>{offset=Math.max(0,offset-limit);await loadLibrary();});
$("next").onclick=run(async()=>{if(offset+limit<total){offset+=limit;await loadLibrary();}});
$("clear-selection").onclick=()=>{selection=[];renderSelection();};
$("collection-form").onsubmit=run(async e=>{e.preventDefault();if(!selection.length)throw Error("Select at least one item.");await api("/api/collections",{method:"POST",body:JSON.stringify({name:$("collection-name").value,media_ids:selection.map(x=>x.id)})});selection=[];$("collection-name").value="";renderSelection();await loadCollections();status("Collection saved.");});
document.addEventListener("visibilitychange",()=>{if(document.visibilityState==="hidden")saveProgress().catch(()=>{});});
window.addEventListener("offline",()=>{if(user){signedOut("Server connection lost. Reconnect to sign in.");}else $("login-status").textContent="Offline. Reconnect to your home server."});
window.addEventListener("online",()=>{if(!user)$("login-status").textContent="Connection available. Sign in when ready.";});
(async()=>{try{const profile=await api("/api/auth/me");await showDashboard(profile);}catch(e){signedOut(navigator.onLine?"":"Offline. Reconnect to your home server.");}})();
if("serviceWorker" in navigator&&window.isSecureContext)navigator.serviceWorker.register("/client/sw.js",{scope:"/client/"}).catch(()=>{});

