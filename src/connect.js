// Settings → Connect, Metadata and Metadata Source.
// The events of both apps in the order of the originals. The last value names the events that must be on as well.
const connectionEvents=[['grab','On Grab'],['download','On File Import'],['upgrade','On File Upgrade',['download']],['complete','On Import Complete'],['rename','On Rename'],['added','On Movie or Series Add'],['deleted','On Movie or Series Delete'],['fileDeleted','On File Delete'],['fileReplaced','On File Delete For Upgrade',['fileDeleted']],
 ['health','On Health Issue'],['restored','On Health Restored'],['warnings','Include Health Warnings',['health','restored']],['update','On Application Update'],['manual','On Manual Interaction Required'],['request','On Request']]
// What only one app has says so.
const oneType=e=>e.movies===e.series?'':e.movies?' (Movies only)':' (Series only)'
async function connectionEditor(c){
 const saved=!!c.id,act=(action,more={})=>api('connection-action',{...data(),action,...more}),inputs=providerFields(c.fields,act),tags=await callApp('movie','GET','tag'),events=el('div','','checks')
 const f=form([['name','Name',c.name||c.implementationName,'text',true],'Notification Triggers',['tags','Tags',c.tagNames||'','text',false,{help:'Only for movies and series with one of these tags. Without tags, for all.'}],'Settings'],'Save',()=>changeTried('save-connection',data()))
 const boxes=new Map(connectionEvents.map(([key,text])=>{
  const e=c.events[key],x=el('input'),l=el('label',text+(e.supported?oneType(e):''));x.type='checkbox';x.name='event.'+key;x.checked=e.on;x.disabled=!e.supported
  if(!e.supported)l.title='This kind of connection has no such event';l.prepend(x);events.append(l);return [key,x]
 }))
 const data=()=>{const d=f.read();return {...saved?{id:c.id}:{},tags:d.tags,body:JSON.stringify({implementation:c.implementation,name:d.name,fields:inputs.read(),events:Object.fromEntries([...boxes].filter(([key])=>c.events[key].supported).map(([key,x])=>[key,x.checked]))})}}
 const look=()=>{for(const [key,,needs] of connectionEvents)if(needs)boxes.get(key).closest('label').hidden=!needs.some(n=>boxes.get(n).checked)}
 const [triggers,settings]=[...f.querySelectorAll('h3')];triggers.after(el('p','The events that this connection hears about.'),events);settings.after(...inputs.nodes.map(n=>n.node))
 f.addEventListener('change',look);look();watchFields(f,()=>inputs.read());suggestTags(f.elements.tags,tags.map(t=>t.label))
 f.lastElementChild.prepend(...inputs.tools,button('Test',async()=>{if(f.reportValidity())note((await api('test-connection',data())).message)}))
 popup((saved?'Edit':'Add')+' Connection • '+c.implementationName,asking(f))
}
async function connectPage(gen){
 const [rows,kinds]=await Promise.all([api('connections'),api('connection-kinds')]);if(gen!==seq)return
 const add=()=>picker('Add Connection',[['',kinds.map(k=>({name:k.implementationName,hint:k.app?'For '+(k.app==='radarr'?'movies':'series'):'',open:()=>connectionEditor(k)}))]]),cards=el('div','','cards')
 tool('Add','Add Connection',add)
 $('panel').append(el('h1','Connect'),el('p','Connections send messages through other services, such as Discord, Telegram or email, about grabs, imports, problems and requests. Only use destinations you trust. Secrets are stored in plain text.'))
 cards.append(...rows.map(c=>{
  const on=connectionEvents.filter(([key,,needs])=>c.events[key].on&&(!needs||needs.some(n=>c.events[n].on)))
  return block('card',block('cardhead',raw(link(c.name,()=>connectionEditor(c))),badge(on.length?'Enabled':'Disabled',on.length?'good':'')),
   block('cardbody',block('labels',raw(el('span',c.implementationName)),...on.map(([key,text])=>badge(text+oneType(c.events[key])))),c.tagNames?raw(el('small',c.tagNames)):'',c.paused?badge('Paused after failures until '+when(c.paused),'bad'):''),
   actions(button('Edit',()=>connectionEditor(c)),button('Test',()=>change('test-connection',{id:c.id})),button('Remove',()=>leave('connection',c.name,'remove-connection',{id:c.id}))))
 }))
 // Without its own address, a message about a request can't lead to the page where it is approved.
 if(rows.some(c=>c.events.request.on)&&!prefs.host?.applicationUrl)$('panel').append(block('warning',el('p','Messages about requests can open the Requests page, once Slayarr knows its address. Choose one that also works on your phone. You can change it later under General, as Application URL.'),
  actions(button('Use '+location.origin+BASE,async()=>{await storePreferences('host',{applicationUrl:location.origin+BASE});await render()}))))
 $('panel').append(rows.length?cards:el('p','There are no connections yet. Add one to be told about grabs, imports, problems and requests.'),actions(button('Add Connection',add,'primary')))
}

// Metadata files, for each type its own
function metadataEditor(kind,w){
 const inputs=providerFields(w.fields),f=form([['enable','Enable',Number(w.enable),addYes,false,{help:'Writes these files beside '+(kind==='movie'?'movies':'episodes')}],'Settings'],'Save',async()=>{
  await callApp(kind,'PUT','metadata/'+w.id,{body:{...w,enable:f.elements.enable.value==='1',fields:inputs.read()}});await finished('Saved metadata settings')
 })
 f.querySelector('h3').after(...w.message?[el('p',w.message.message,'warning')]:[],...inputs.nodes.map(n=>n.node));watchFields(f,()=>inputs.read());f.lastElementChild.prepend(...inputs.tools)
 popup('Edit Metadata • '+w.name,asking(f))
}
async function metadataPage(gen){
 const [films,series,p]=await Promise.all([callApp('movie','GET','metadata'),callApp('series','GET','metadata'),api('preferences')]);if(gen!==seq)return
 settingsTools();$('panel').append(el('h1','Metadata'),el('p','Writes files for media players beside movies and episodes when they are imported or refreshed. A file that came with a release keeps its contents under a name that ends in -orig.'))
 for(const [kind,name] of libraryNames){
  const cards=el('div','','cards')
  cards.append(...(kind==='movie'?films:series).map(w=>block('card',block('cardhead',raw(link(w.name,()=>metadataEditor(kind,w))),badge(w.enable?'Enabled':'Disabled',w.enable?'good':'')),
   block('cardbody',w.enable?block('labels',...w.fields.filter(f=>f.value===true).map(f=>badge(f.label))):''),actions(button('Edit',()=>metadataEditor(kind,w))))))
  $('panel').append(el('h2',name),cards)
 }
 settingGroup('Options',{ratings:p.ratings},[['ratings','certificationCountry','Certification Country',p.countries.map(c=>[c,c.toUpperCase()])]],{caption:'The country whose age ratings are shown, for movies and series.'})
}

// Where names, dates and pictures come from
async function metadataSourcePage(gen){
 const [o,p]=await Promise.all([api('options'),api('preferences')]);if(gen!==seq)return
 const configure=d=>api('configure',d),wait=o.tmdbPaused?'New TMDB requests are paused. Check your key and permissions before resuming.':o.tmdbWait>0?'No requests for '+Math.ceil(o.tmdbWait/60)+' minutes.':o.tmdbWait<0?'Cooldown storage unavailable. Requests are blocked.':''
 settingsTools();$('panel').append(el('h1','Metadata Source'),el('p','Names, dates, plots and pictures of movies and series come from TMDB.'),el('h3','TMDB'),
  settingsForm('tmdb',[['tmdb','TMDB API key or read access token','','password',false,{help:o.tmdb?'A key is saved. Leave this empty to keep it.':'Movies and series use the same key. It is stored here in plain text.'}]],configure),
  actions(button(o.tmdbPaused?'Resume TMDB':'Pause TMDB',()=>change('pause-tmdb',{pause:o.tmdbPaused?0:1})),!o.tmdbPaused&&o.tmdbWait===0?button('Test TMDB',()=>change('tmdb-test')):''),wait?el('p',wait):'',
  settingsForm('refresh',[['metadata','Refresh titles by themselves',Number(!!o.metadata),addYes,false,{help:'Reads the details of each title again from time to time'}]],configure))
 settingGroup('Language',{metadata:p.metadata},[['metadata','preferredMetadataLanguage','Preferred Metadata Language for Series',p.languages.filter(l=>l.id).map(l=>[l.id,l.name])]])
 $('panel').append(el('p','The language of movies is set under UI.'),el('h3','Scene Numbering'),el('p','Anime releases are often numbered differently from TMDB. TheXEM (thexem.info) lists those numbers and other release names. Slayarr fetches its lists once a day, and only asks about your anime series, by TheTVDB ID.'),
  o.xemPaused?actions(el('p','TheXEM refused access, so requests have stopped.'),button('Resume TheXEM',()=>change('resume-xem'))):o.xemWait>0?el('p','No requests for '+Math.ceil(o.xemWait/60)+' minutes after a failure.'):'',settingsForm('scene',[['xem','Use TheXEM',Number(!!o.xem),addYes]],configure))
 const logo=el('img');logo.src=BASE+'/tmdb.svg';logo.alt='TMDB';logo.className='tmdbcredit'
 const credit=el('a','The Movie Database');credit.href='https://www.themoviedb.org';credit.rel='noopener noreferrer';credit.target='_blank'
 $('panel').append(block('credit',el('strong','Credits'),logo,credit,el('p','This product uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.')),el('p','Use your own authorized TMDB credentials. Review licensing before commercial use. Metadata and posters share a limit of two requests per second and 1,200 requests per rolling hour. Saved TMDB plots, cast, ratings and artwork expire after 180 days unless refreshed. See System for active pauses.'))
}
