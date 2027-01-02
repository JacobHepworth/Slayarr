// The first setup, one step after the other. Each step uses the forms of the settings page it stands for.
const setupSteps=[['account','Account'],['tmdb','TMDB'],['folders','Folders'],['import','Import'],['indexers','Indexers'],['clients','Download Clients'],['finish','Finish']]
// What Slayarr works without. It is offered, but never counts as missing.
const optionalStep=k=>['import','indexers'].includes(k)
// A mistyped key would make TMDB refuse Slayarr for an hour, so it is looked at before it is sent.
const looksLikeKey=k=>/^[0-9a-f]{32}$/i.test(k)||/^[\w-]+\.[\w-]+\.[\w-]+$/.test(k)
async function saveKey(tmdb){
 tmdb=tmdb.trim()
 if(!looksLikeKey(tmdb))throw Error('This is not a TMDB key. An API key has 32 letters and digits. A read access token is much longer and has two dots.')
 await api('configure',{tmdb})
 let o=await api('options')
 if(o.tmdbPaused){await api('pause-tmdb',{pause:0});o=await api('options')}
 if(o.tmdbWait>0)return 'Key saved. TMDB refused or limited earlier requests, so Slayarr asks again in '+Math.ceil(o.tmdbWait/60)+' minutes.'
 await api('tmdb-test');return 'TMDB accepted the key'
}
// What an import brought without its password or key, and how it was switched on there. Once it is on here, it lacks nothing.
const importedModes={enableRss:'rss',enableAutomaticSearch:'automatic',enableInteractiveSearch:'interactive'}
function lacking(waiting,list,name,off){return (waiting||[]).filter(w=>w.list===list&&w.name.toLowerCase()===name.toLowerCase()&&off(w))}
const clientLacks=(c,waiting)=>lacking(waiting,'downloadclient',c.name,()=>!c.enable)
const indexerLacks=(r,waiting)=>lacking(waiting,'indexer',r.title,w=>!modeNames.some(([m])=>r[w.kind]?.[m]))
// The same with its switches as they were there, so that only the password or key is left to enter.
const filledClient=(c,lacks)=>lacks.some(w=>w.on.length)?{...c,enable:true}:c
function filledIndexer(r,lacks){
 const out={...r}
 for(const w of lacks){if(w.on.length)out.enabled=true;out[w.kind]={...r[w.kind],used:true,...Object.fromEntries(w.on.map(s=>[importedModes[s],true]))}}
 return out
}
async function setupPage(gen){
 const [o,d,sources,films,series,maps]=await Promise.all([api('options'),api('dashboard'),api('indexer-rows'),api('managed-roots',{kind:'movie'}),api('managed-roots',{kind:'series'}),api('mappings')]);if(gen!==seq)return
 const lacks=new Map([...sources.map(r=>[r,indexerLacks(r,o.import_waiting)]),...o.clients.map(c=>[c,clientLacks(c,o.import_waiting)])]),ready=all=>all.length>0&&!all.some(x=>lacks.get(x).length)
 const own=[...films,...series].filter(r=>r.accessible&&r.made),done={account:o.protected,tmdb:o.tmdb&&!o.tmdbPaused,folders:own.length>0,import:d.movies+d.series>0,indexers:ready(sources),clients:ready(o.clients)}
 const at=Math.max(0,setupSteps.findIndex(([k])=>k===(q||setupSteps.find(([k])=>!done[k]&&!optionalStep(k))[0]))),[step,name]=setupSteps[at],to=n=>go('Setup',setupSteps[n][0])
 const list=el('ol','','setupsteps')
 list.append(...setupSteps.map(([k,text],n)=>{const b=button('',()=>to(n),done[k]?'done':'');b.append(done[k]?icon('Check'):el('span',String(n+1)),el('strong',text));if(optionalStep(k)&&!done[k])b.append(el('small','Optional'));if(n===at)b.ariaCurrent='step';b.ariaLabel=text+(done[k]?', done':optionalStep(k)?', optional':'');const li=el('li');li.append(b);return li}))
 const site=(text,address)=>{const a=el('a',text);a.href=address;a.target='_blank';a.rel='noopener noreferrer';return a}
 const rows=(all,none)=>all.length?block('setuplist',...all):el('p',none)
 // A name opens its settings, filled in with what is known.
 const entry=(x,name,kind,on,open)=>{const n=raw(dashRow('',kind,lacks.get(x).length?badge('Needs its password or key','warn'):badge(on?'Enabled':'Disabled',on?'good':'')));n.querySelector('.rowtext>div').append(link(name,open));return n}
 const imported=all=>all.some(x=>lacks.get(x).length)?[el('p','Your import filled these in. Radarr and Sonarr keep passwords and keys to themselves, so open each marked one, enter what is missing and save.')]:[]
 const parts={
  account:()=>o.protected?[el('p','The administrator has an account, and everyone signs in. You can add more people now or later.'),actions(button('Users',()=>go('Users')),button('Media Server',()=>go('Media Server')))]
   :[el('p','Only this computer can open Slayarr until the administrator has an account.'),actions(button('Create account',()=>firstAccount({first:{}}),'primary'))],
  tmdb:()=>{
   const how=el('ol'),item=(...nodes)=>{const li=el('li');li.append(...nodes);how.append(li)}
   item('Create a free account at ',site('themoviedb.org','https://www.themoviedb.org/signup'),'.');item('Request a key for personal use under ',site('Settings → API','https://www.themoviedb.org/settings/api'),'.');item('Copy the API key or the read access token, and paste it here.')
   return [el('p','Names, dates, plots and pictures of movies and series come from TMDB, with a key of your own. Without one, Slayarr can’t look up titles.'),how,
    o.tmdb?el('p',o.tmdbPaused?'TMDB refused the saved key. Enter another one.':'A key is saved.',o.tmdbPaused?'warning':''):'',
    form([['tmdb',o.tmdb?'Another key or token':'API key or read access token','','password',true,{help:'It is stored here in plain text'}]],'Save and test',async v=>{const text=await saveKey(v.tmdb);to(at+1);await render();note(text)}),
    el('small','This product uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.')]
  },
  folders:()=>[el('p','Show Slayarr which folders hold your movies and which hold your series. You can choose several of each. They are inside media, the folder of your computer that is named under volumes in docker-compose.yml.'),
   ...[['Movies',films,'media/Movies'],['Series',series,'media/Series']].flatMap(([text,all,usual])=>{
    const short=r=>r.path.replace(/^.*?\/(?=media(?:\/|$))/,''),there=realFolders(all),target=there.find(r=>short(r)===usual)
    return [el('h3',text),
     rows(there.map(r=>raw(dashRow(short(r),r.accessible&&r.freeSpace!=null?size(r.freeSpace)+' free':'',r.accessible?target===r&&there.length>1?badge('New titles go here'):'':badge('Unavailable','bad')))),'No folder chosen yet.'),
     actions(addFolderButton(text==='Movies'?'movie':'series',there.length?'':'primary'))]}),
   el('h3','Downloads'),el('p','Nothing to choose here. Finished downloads are read where your download client saves them. For that, give Slayarr the same folder under the same path as the client, such as /downloads.'),
   ''],
  import:()=>[el('p',done.import?'Slayarr has '+d.movies+(d.movies===1?' movie':' movies')+' and '+d.series+' series.':'This step is optional. Bring the library you have, or start empty and add titles later. Your files stay where they are.'),
   el('h3','From Radarr or Sonarr'),el('p','Takes over titles, files, profiles, tags, settings and history, from the running program or a backup. Indexers and download clients come along, so do this before the next steps.'),actions(button('Import from Radarr or Sonarr',importBackup,done.import?'':'primary')),
   el('h3','From folders'),el('p','Matches the folders you have with TMDB. This needs a TMDB key.'),actions(button('Import Movies',()=>go('Library Import','','movie')),button('Import Series',()=>go('Library Import','','series')))],
  indexers:()=>[el('p','This step is optional. Without indexers, Slayarr still manages your library and imports what you have, but doesn’t look for releases. You can add them at any time under Settings → Indexers.'),el('p','Indexers are where Slayarr looks for releases. Newznab and Torznab addresses work right away. Indexers that Prowlarr knows through a definition file (.yml) run in Slayarr itself: import the files, or enter an address that lists them. Slayarr doesn’t supply any.'),
   ...imported(sources),rows(sources.map(r=>entry(r,r.title,r.implementationName||r.kind,r.enabled,async()=>indexerEditor(filledIndexer(r,lacks.get(r)),await indexerExtra()))),'No indexers yet.'),
   actions(button('Add Indexer',indexer,done.indexers?'':'primary'),button('Import definitions',importDefinitions)),
   form([['definition_source','Address of the definitions (https)',o.definition_source||'','url',false,{help:'Optional. Add Indexer then shows what it offers.'}]],'Save address',v=>change('configure',v))],
  clients:()=>[el('p','The programs that download what Slayarr finds. Slayarr reads finished downloads from the folder that the client names, so it needs to see that folder too.'),
   ...imported(o.clients),rows(o.clients.map(c=>entry(c,c.name,c.implementationName,c.enable,()=>clientEditor(filledClient(c,lacks.get(c))))),'No download clients yet.'),
   actions(button('Add Download Client',addClient,done.clients?'':'primary'),button('Add Remote Path Mapping',()=>mappingEditor())),el('small','A mapping is only needed when the client has another name for that folder.'),
   ...maps.length?[el('h3','Remote Path Mappings'),rows(maps.map(m=>{const n=raw(dashRow('',m.localPath,''));n.querySelector('.rowtext>div').append(link(m.host+' '+m.remotePath,()=>mappingEditor(m)));return n}))]:[]],
  finish:()=>{
   const open=setupSteps.filter(([k])=>k!=='finish'&&!done[k]&&(!optionalStep(k)||k==='indexers'&&sources.length))
   return [el('p',open.length?'You can finish now and do the rest later under Settings. Still open:':'Everything is set up.'),
    open.length?actions(...open.map(([k,text])=>button(text,()=>go('Setup',k)))):'',
    el('p',d.scheduled&&o.dispatch?'Slayarr works by itself from here on: it '+(done.indexers?'looks for releases, sends what fits to your download clients and ':'')+'imports what your download clients have finished.':'Slayarr doesn’t do everything by itself yet. See Tasks and Download Clients.'),
    el('h3','Worth a look'),actions(...['Profiles','Media Management','Connect','Requests','Tasks'].map(k=>button(k==='Requests'?'Request Settings':k,()=>go(k==='Requests'?'Request Settings':k))))]
  }
 }
 const close=button('Finish setup',async()=>{await api('finish-setup');go('Dashboard')},'primary')
 $('panel').append(el('h1','Setup'),list,block('setupstep',el('h2',name),...parts[step]()),
  block('setupnav',at?button('Back',()=>to(at-1)):'',step==='finish'?close:button(done[step]?'Next':optionalStep(step)?'Skip':'Skip for now',()=>to(at+1),done[step]?'primary':'')))
}
