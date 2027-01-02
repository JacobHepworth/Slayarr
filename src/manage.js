async function fileBrowser(gen){
 tool('Refresh','Refresh',render)
 tool('Library','Library',()=>go('Library'))
 tool('Import','Manual Import',()=>manualImport(q.replace(/\/+$/,'')))
 let d=await api('filesystem',{path:q&&!q.endsWith('/')?q+'/':q,includeFiles:1});if(gen!==seq)return
 const path=block('bar',link('All folders',()=>go('Files','/')),link('Media',()=>go('Files','media/')))
 let parts=q.startsWith('/')?['']:[]
 for(const part of q.split('/').filter(Boolean)){
  parts.push(part);let dest=parts.join('/')+'/'
  path.append(el('small','/'),link(part,()=>go('Files',dest)))
 }
 $('panel').append(el('h2','Files'),path)
 if(d.parent)tool('Back','Parent folder',()=>go('Files',d.parent))
 if(!d.files.length&&!d.directories.length)return empty('Nothing here','This folder is empty or cannot be read.')
 table(['Name','Type','Size','Last modified'],[...d.directories,...d.files],i=>[
 i.type==='folder'?link(i.name,()=>go('Files',i.path)):i.name,i.extension||'Folder',i.type==='folder'?'—':size(i.size),when(i.lastModified)])
}
function locateRemote(i={}){
 popup('Locate downloaded file',form([['host','Host',i.host,'text',true],['path','Remote file',i.remotePath,'text',true]],'Locate',async d=>{
  const v=await api('map-path',d)
  const file=v.file[0]==='/'?v.file:'inbox/'+v.file,row=(await api('importable',{folder:file})).find(r=>r.file===v.file)
  if(!row)throw Error('There is no video at '+file)
  if(row.done)throw Error('This file is already imported.')
  return importFolder(file.split('/').slice(0,-1).join('/'))
 }))
}
async function profilePage(gen){
 const profiles=await api('sync-profiles'),kind='appprofile',opts=[[1,'On'],[0,'Off']];if(gen!==seq)return
 const edit=(i={})=>popup('Sync Profile',form([['name','Profile name',i.name,'text',true],['rss','RSS Sync',i.enableRss===false?0:1,opts],['auto','Automatic Search',i.enableAutomaticSearch===false?0:1,opts],['manual','Interactive Search',i.enableInteractiveSearch===false?0:1,opts],['seeds','Minimum seeders',i.minimumSeeders||0,'number',true]],'Save',v=>change('save-profile',{kind,id:i.id||'',body:JSON.stringify({name:v.name,enableRss:v.rss==='1',enableAutomaticSearch:v.auto==='1',enableInteractiveSearch:v.manual==='1',minimumSeeders:Number(v.seeds)})})))
 tool('Add','Add Profile',()=>edit())
 $('panel').append(el('h2',page),el('p','Assign a profile from an indexer’s search settings. Its search modes replace the individual switches. The minimum seeder count applies to automatic matching.'))
 if(!profiles.length)return empty('No profiles yet','Add a profile to share rules across your library.',button('Add Profile',()=>edit(),'primary'))
 tool('Indexers','Indexers',()=>go('Indexers'))
 table(['Name','RSS','Automatic','Interactive','Min seeders','Actions'],profiles,i=>[i.name,...[i.enableRss,i.enableAutomaticSearch,i.enableInteractiveSearch].map(v=>badge(v?'On':'Off',v?'good':'')),i.minimumSeeders,actions(button('Edit',()=>edit(i)),button('Remove',()=>leave('sync profile',i.name,'delete-profile',{kind,id:i.id})))])
}
async function flagPage(gen){
 const {rules,flags}=await api('flag-filters');if(gen!==seq)return
 function edit(i={}){
  const choices=block('choices')
  for(const flag of flags){
   const label=el('label',flag.name),key=flag.nameLower
   const value=i.required?.split(',').includes(key)?'required':i.excluded?.split(',').includes(key)?'excluded':''
   const s=select([['','Any'],['required','Require'],['excluded','Exclude']],value)
   s.name=key;label.append(s);choices.append(label)
  }
  popup('Indexer flags',choices,form([['tag','Tags, separated by commas (blank for all)',i.tag]],'Save',v=>{
    const names=state=>[...choices.querySelectorAll('select')].filter(s=>s.value===state).map(s=>s.name).join(',')
    return change('save-flags',{tag:v.tag,required:names('required'),excluded:names('excluded')})
  }))
 }
 tool('Add','Add Rule',()=>edit())
 $('panel').append(el('h2','Indexer Flags'),el('p','Automatic matching requires any one required flag and rejects a release containing an excluded flag. Some feeds omit flags.'))
 if(!rules.length)return empty('No flag restrictions','Set a default policy or restrict a tagged group of titles.',button('Add Rule',()=>edit(),'primary'))
 table(['Tag','Require any','Exclude','Actions'],rules,i=>[i.tag||'Default',i.required||'—',i.excluded||'—',actions(button('Edit',()=>edit(i)),button('Remove',()=>leave('indexer flag rule for',i.tag||'Default','save-flags',{tag:i.tag})))])
}

// The fields of a set of conditions, and the button that adds one. `tags` names the tags to choose from, and `ready`
// has conditions that are filled in already.
function conditionFields(schema,specs,tags=[],ready=[]){
 const list=el('div'),kindName=s=>s.implementationName.replace(/ \((movies|series)\)$/,'')
 function draw(){
  list.replaceChildren(...specs.map((s,n)=>{
   const box=el('fieldset'),grid=el('div','','fields');box.append(el('legend',s.implementationName),grid)
   const add=(caption,input,help)=>{const l=el('label',caption);l.append(input);grid.append(explain(l,{help}))}
   const text=(value,save,type='text')=>{const x=el('input');x.type=type;if(type==='checkbox')x.checked=value;else x.value=value??'';x.step='any';x.onchange=()=>save(type==='checkbox'?x.checked:type==='number'?Number(x.value):x.value);return x}
   add('Name',text(s.name,v=>{s.name=v}))
   for(const x of s.fields){
   const choices=x.selectOptions?.map(o=>[o.value,o.name])||{qualityProfile:qualities,movieTag:tags,seriesTag:tags}[x.type]
   if(choices){if(x.value!==null&&!choices.some(c=>c[0]===x.value)){if(s.fresh&&choices.length)x.value=choices[0][0];else choices.push([x.value,String(x.value)])}add(x.label,select(choices,x.value,v=>{x.value=Number(v)}))}
   else if(x.type==='tag')add(x.label+', separated by commas',text((x.value||[]).join(', '),v=>{x.value=v.split(',').map(s=>s.trim()).filter(Boolean)}))
   else add(x.label,text(x.value,v=>{x.value=v},{number:'number',checkbox:'checkbox'}[x.type]||'text'))
  }
   add('Negate',text(s.negate,v=>{s.negate=v},'checkbox'),'Counts when this '+kindName(s)+' condition does not match')
   add('Required',text(s.required,v=>{s.required=v},'checkbox'),'Must always be met. Otherwise one of several '+kindName(s)+' conditions is enough.')
   grid.append(actions(button('Clone condition',()=>{const copy=structuredClone(s);copy.name+=' - Copy';specs.splice(n+1,0,copy);draw()}),button('Remove condition',()=>{specs.splice(n,1);draw()})))
   return box
  }))
 }
 draw()
 const kind=select([...schema.map(s=>[s.implementation,s.implementationName]),...ready.map((s,n)=>['ready-'+n,s.implementationName+': '+s.name])],schema[0].implementation);kind.ariaLabel='Type of condition'
 const add=el('div','','actions');add.append(kind,button('Add condition',()=>{
  const own=ready[/^ready-(\d+)$/.exec(kind.value)?.[1]],s=structuredClone(own||schema.find(s=>s.implementation===kind.value));if(!own){s.name=kindName(s);s.fresh=true}
  delete s.presets;specs.push(s);draw()
 }))
 return [list,add]
}
async function tagRuleEditor(r={kind:'movie'}){
 const [schema,tags]=await Promise.all([api('tag-schema',{kind:r.kind}),api('tags')]),specs=(r.specifications||[]).map(s=>structuredClone(s))
 const [list,add]=conditionFields(schema,specs,tags.map(t=>[t.id,t.title]))
 const f=form([['title','Name',r.title,'text',true],['tag','Tags, separated by commas',r.tag,'text',true],['remove','When the conditions stop matching',Number(r.remove||0),[[0,'Keep its tags'],[1,'Remove its tags']]]],'Save',d=>change('tag-rule',{...d,kind:r.kind,...(r.id?{id:r.id}:{}),body:JSON.stringify(specs)}));suggestTags(f.elements.tag,tags.map(t=>t.title));watchFields(f,()=>specs)
 f.insertBefore(list,f.lastElementChild);f.insertBefore(add,f.lastElementChild)
 popup('Auto tagging for '+({movie:'movies',episode:'series'}[r.kind]||'both'),el('p','Conditions of the same type are alternatives. Every type must match, and an always required condition can never be skipped.'),asking(f))
}
async function assignQuality(ids){
 if(!ids.length)throw Error('Select one or more titles.')
 const data=ids.length===1?await api('quality-for',{id:ids[0]}):await api('quality')
 popup('Set quality for '+ids.length+(ids.length===1?' title':' titles'),form([['profile','Quality profile',data.selected||1080,data.profiles.map(i=>[i.id,i.name]),true]],'Apply',d=>change('quality-assign',{...d,ids:ids.join(',')})),button('Manage profiles',()=>go('Profiles')))
}

async function unlisted(gen){
 tool('Refresh','Scan Media',scan)
 const rows=await api('ignored-files');if(seq!==gen)return
 $('panel').append(el('h2','Unlisted Files'),el('p','Restore a file, then scan media to re-create the library entry. List exclusions are managed separately under Import Lists.'))
 if(!rows.length)return empty('No unlisted files','Files retained after library removal will appear here.')
 table(['Title','Path','Removed','Actions'],rows,i=>[i.title,i.path,when(i.stamp),button('Restore',()=>change('restore-file',{key:i.key}))])
}

// Keep route names stable when the displayed language changes.
let prefs=null
function tr(label){return prefs?.words?.[label]??label}
async function storePreferences(section,body){prefs=await api('save-preferences',{section,body:JSON.stringify(body)})}
// Themes
const themes=[['hero','light',false,'Hero (light)'],['hero','dark',false,'Hero (dark)'],['villain','light',false,'Villain (light)'],['villain','dark',false,'Villain (dark)'],
 ['hero','light',true,'Hero (light, color blind)'],['hero','dark',true,'Hero (dark, color blind)'],['villain','light',true,'Villain (light, color blind)'],['villain','dark',true,'Villain (dark, color blind)']]
// Older versions kept light or dark in the browser. That counts until the next choice.
function themeSide(){return localStorage.theme||prefs?.ui.theme||'auto'}
function currentTheme(){
 const side=themeSide()
 return side==='auto'?matchMedia('(prefers-color-scheme: dark)').matches?'dark':'light':side
}
async function setTheme(choice){
 // The rest of the page stays as it is, with anything typed into it.
 try{prefs=await api('save-preferences',{section:'ui',body:JSON.stringify(choice)});localStorage.removeItem('theme')}finally{nav()}
}
function markThemes(root=document){
 for(const look of root.querySelectorAll('.look'))look.setAttribute('aria-pressed',String(look.dataset.style===prefs?.style&&look.dataset.side===currentTheme()&&look.dataset.blind===String(!!prefs?.colorBlind)))
 for(const auto of root.querySelectorAll('.autoside'))auto.checked=themeSide()==='auto'
 for(const contrast of root.querySelectorAll('.contrast'))contrast.checked=!!prefs?.highContrast
}
function themePicker(){
 const looks=themes.map(([style,side,blind,name])=>{
  const look=button(name,()=>setTheme({style,theme:side,colorBlind:blind}),'look')
  look.dataset.style=style;look.dataset.side=side;look.dataset.blind=String(blind);look.prepend(el('span','','sample'))
  return look
 })
 const auto=el('input','','autoside'),label=el('label','','followside')
 auto.type='checkbox';auto.onchange=()=>run(()=>setTheme({theme:auto.checked?'auto':currentTheme()}))
 label.append(auto,el('span','Choose light or dark like the device'))
 const contrast=el('input','','contrast'),beside=el('label','','followside')
 contrast.type='checkbox';contrast.onchange=()=>run(()=>setTheme({highContrast:contrast.checked}))
 beside.append(contrast,el('span','High contrast'))
 const box=block('themepicker',block('looks',...looks),label,beside)
 markThemes(box)
 return box
}
// End of themes
// Formats as Radarr and Sonarr store them. A part in brackets, as in h(:mm)a, is left out when it is zero.
function formatDate(date,format){
 const two=n=>String(n).padStart(2,'0'),name=options=>date.toLocaleString(prefs.locale,options),hour=date.getHours()%12||12
 const parts={YYYY:date.getFullYear(),YY:two(date.getFullYear()%100),MMMM:name({month:'long'}),MMM:name({month:'short'}),MM:two(date.getMonth()+1),M:date.getMonth()+1,DD:two(date.getDate()),D:date.getDate(),dddd:name({weekday:'long'}),ddd:name({weekday:'short'}),HH:two(date.getHours()),H:date.getHours(),hh:two(hour),h:hour,mm:two(date.getMinutes()),ss:two(date.getSeconds()),a:date.getHours()<12?'am':'pm',A:date.getHours()<12?'AM':'PM'}
 return format.replace(/\((.*?)\)/g,(all,inner)=>date.getMinutes()?inner:'').replace(/YYYY|YY|MMMM|MMM|MM|M|DD|D|dddd|ddd|HH|H|hh|h|mm|ss|a|A/g,part=>parts[part])
}
// A calendar day such as 2010-09-30.
function day(text){
 const [y,m,d]=(text||'').slice(0,10).split('-').map(Number)
 if(!d)return text||''
 const date=new Date(y,m-1,d),today=inZone(new Date());today.setHours(0,0,0,0)
 const away=Math.round((date-today)/86400000)
 if(prefs.look.showRelativeDates){
  if(Math.abs(away)<2)return ['Yesterday','Today','Tomorrow'][away+1]
  if(away>1&&away<7)return formatDate(date,'dddd')
 }
 return formatDate(date,prefs.look.shortDateFormat)
}
// The same moment as the clocks of the chosen time zone show it. Without a choice, those of the device count.
function inZone(date){
 const zone=prefs?.seriesui?.timeZone;if(!zone||isNaN(date))return date
 try{
  const part=Object.fromEntries(new Intl.DateTimeFormat('en-US',{timeZone:zone,hourCycle:'h23',year:'numeric',month:'numeric',day:'numeric',hour:'numeric',minute:'numeric',second:'numeric'}).formatToParts(date).map(p=>[p.type,Number(p.value)]))
  return new Date(part.year,part.month-1,part.day,part.hour,part.minute,part.second)
 }catch{return date}
}
// A moment in local time. The server's own times have no zone and are UTC.
const localTime=text=>inZone(new Date(/^\d{4}-\d\d-\d\d \d\d:\d\d(:\d\d(\.\d+)?)?$/.test(text)?text.replace(' ','T')+'Z':text))
function moment(text){
 const date=localTime(text)
 return formatDate(date,prefs.look.shortDateFormat)+' '+formatDate(date,prefs.look.timeFormat)
}
// The same with the long date and the seconds, as the title of a time that is shown in short.
const withSeconds=()=>prefs.look.timeFormat.replace(/\(?:mm\)?/,':mm:ss')
function exactTime(text){const date=localTime(text);return formatDate(date,prefs.look.longDateFormat)+' '+formatDate(date,withSeconds())}
function when(text,none='—'){return text?moment(text):none}
function runtime(minutes){return prefs.look.movieRuntimeFormat==='minutes'||minutes<60?minutes+' min':Math.floor(minutes/60)+'h '+minutes%60+'m'}
// The server already sent the page in the saved style. This follows a change of it.
function showStyle(){
 const style=prefs?.style
 if(prefs){document.body.classList.toggle('colorblind',!!prefs.colorBlind);document.body.classList.toggle('highcontrast',!!prefs.highContrast)}
 if(!style||document.body.classList.contains(style))return
 document.body.classList.remove('hero','villain');document.body.classList.add(style)
 $('brand').querySelector('img').src=document.querySelector('link[type="image/svg+xml"]').href=BASE+'/'+style+'.svg'
}
async function applicationsPage(gen){
 tool('Refresh','Refresh',render)
 const data=await api('applications')
 if(gen!==seq)return
 const p=$('panel')
 p.append(el('h2','Applications'),el('p','The merged movie and series libraries share local indexers. Choose which sources each library can use for matching and automatic sending. Global indexer search remains available.'))
 for(const target of data.targets){
   const selected=target.fields.find(f=>f.name==='indexerIds').value
   const fields=[['name','Name',target.name,'text',true],['sync','Sync level',target.syncLevel,[['fullSync','Full sync'],['disabled','Disabled']]],['all','Indexer selection',Number(target.fields[0].value),[[1,'All current and future indexers'],[0,'Selected indexers only']]]]
   for(const item of data.providers)fields.push(['source'+item.id,item.name+(item.enabled?'':' (disabled)'),Number(selected.includes(item.id)),[[1,'Included'],[0,'Excluded']]])
   p.append(el('h3',target.implementationName),form(fields,target.removed?'Restore connection':'Save',d=>{
      const ids=data.providers.filter(i=>d['source'+i.id]==='1').map(i=>i.id)
      const body={...target,name:d.name,syncLevel:d.sync,fields:[{name:'allIndexers',value:d.all==='1'},{name:'indexerIds',value:ids}]}
      return change('save-application',{body:JSON.stringify(body)})
   }))
 }
}

async function proxyPage(gen){
 const [proxies,tags,providers]=await Promise.all([api('local-proxies'),api('tags'),api('proxy-providers')])
 if(seq!==gen)return
 const options=tags.map(t=>[t.id,t.title])
 const label=id=>tags.find(t=>t.id===id)?.title||'Unassigned'
 function edit(item={}){
  if(!tags.length)return go('Tags')
  popup('Local HTTP proxy',el('p','Use a trusted local service. The proxy can see requests from every indexer with this tag.'),form([['title','Name',item.name||'','text',true],['port','Port on 127.0.0.1',item.fields?.find(f=>f.name==='port')?.value||8080,'number',true],['tag','Indexer tag',item.tags?.[0]||tags[0].id,options,true]],'Save',d=>change('save-proxy',{...d,id:item.id||''})))
 }
 tool('Add',tags.length?'Add Proxy':'Create Tag',()=>edit())
 tool('View','Tags',()=>go('Tags'))
 $('panel').append(el('h2','Indexer Proxies'),el('p','Assign a matching tag to route indexer requests through a local HTTP proxy. Test requests capabilities from the first enabled matching indexer.'))
 if(proxies.length)table(['Name','Port','Tag','Actions'],proxies,i=>[i.name,i.fields.find(f=>f.name==='port').value,label(i.tags[0]),actions(button('Edit',()=>edit(i)),button('Test',()=>change('test-proxy',{id:i.id})),button('Remove',()=>leave('proxy',i.name,'remove-proxy',{id:i.id})))])
 if(providers.length){
 $('results').append(el('h3','Indexer assignments'))
 table(['Indexer','Assigned tag','Proxy','Actions'],providers,i=>[i.name,label(i.tags[0]),proxies.find(p=>p.tags[0]===i.tags[0])?.name||'None',button('Edit',()=>popup(i.name,form([['tag','Indexer tag',i.tags[0]||'',[['','Unassigned'],...options]]],'Save',v=>change('assign-proxy',{id:i.id,...v}))))])
 }
}


async function recyclePage(gen){
 const rows=await api('recycled-files')
 if(seq!==gen)return
 tool('Refresh','Scan media',scan)
 $('panel').append(el('h2','Recycle Bin'),el('p','Recycled files keep their disk space and stay in their original folder with a recovery suffix. Restore the original name and scan media to relink them.'))
 if(!rows.length)return empty('No recycled files','Files recycled through library file actions appear here.')
 table(['Original path','Type','Recycled','Actions'],rows,i=>[i.path,i.kind,when(i.stamp),button('Restore',()=>change('recover-video',{id:i.id}))])
}


// After one of them, the other is usually at the same address with its own port.
let otherAddress=''
// Takes in a running Radarr or Sonarr, or a backup of one: first a look at it, then the folders, then the import.
async function importBackup(){
 const upload=async(file,params)=>{
  const res=await fetch(BASE+'/import-backup?'+new URLSearchParams(params),{method:'POST',headers:{'X-Slayarr':'1'},body:file,redirect:'error'})
  const v=await res.json().catch(()=>({}))
  if(!res.ok)throw Error(v.error||'The import failed (HTTP '+res.status+').')
  return v
 }
 const lasting=s=>s<60?'less than a minute left':s<5400?'about '+(s<90?'1 minute':Math.round(s/60)+' minutes')+' left':'about '+(Math.round(s/360)/10)+' hours left'
 // Shows how far an import is until it ends, and gives its result. A proxy may cut off the long request, and the import goes on without it.
 const watch=async(name,number,started)=>{
  const bar=el('div'),step=el('p','Starting'),rest=el('small','Estimating the time left…')
  const draw=p=>{const m=meter(p.percent,100);m.role='progressbar';m.ariaLabel='Import';m.ariaValueNow=String(p.percent);m.ariaValueMin='0';m.ariaValueMax='100';bar.replaceChildren(m);step.textContent=p.step;rest.textContent=p.percent+'% • '+(p.left==null?'Estimating the time left…':lasting(p.left))}
  draw({percent:0,step:'Starting'})
  popup('Importing from '+name,step,bar,rest,el('p','You can close this window. The import goes on, and its result appears when it is done.'))
  let answer,failure
  started?.then(v=>{answer=v},e=>{failure=e})
  for(;;){
   await new Promise(done=>setTimeout(done,answer||failure?0:500))
   if(answer)return answer
   let p
   try{p=await api('import-progress')}catch(e){if(failure)throw failure;continue}
   if(p.running&&(!started||p.number>number))draw(p)
   else if(!started||p.number>number){if(p.error)throw Error(p.error);if(p.result)return p.result}
   else if(failure)throw failure
  }
 }
 const finish=async done=>{
  await render();const hasKey=!!(await api('options')).tmdb
  const show=()=>popup('Import finished',el('p',done.added+' added, '+done.updated+' updated and '+done.files+' files recognised. '+(hasKey?'Their pictures and details come from TMDB one title after another, and appear by themselves. Large libraries take a while, because TMDB may only be asked so often.':'Save a TMDB key to get their pictures and details.')),hasKey?'':actions(button('Enter TMDB key',()=>go('Setup','tmdb'),'primary')),...done.notes.length?[el('h3','Needs your attention'),list(done.notes)]:[],done.left?.length?actions(button('Open Library Import',()=>go('Library Import','',done.app==='sonarr'?'series':'movie'),'primary')):'',page==='Setup'?actions(button('Continue setup',()=>go('Setup','indexers'),'primary')):'')
  // Another window that was opened meanwhile is finished first.
  if($('modal').open&&!$('content').querySelector('[role=progressbar]')){note('Import finished');$('modal').addEventListener('close',show,{once:true})}else show()
 }
 const list=rows=>{const ul=el('ul');ul.append(...rows.map(r=>el('li',r)));return ul}
 // `send` asks the server about one source, with these parameters.
 const choose=async(send,saved)=>{
  const seen=await send({look:1}),name=seen.app==='sonarr'?'Sonarr':'Radarr',what=seen.app==='sonarr'?' series':' films'
  const parts=[el('p','This '+name+(saved?' backup':'')+' has '+seen.titles+what+'. Slayarr may know its folders under other names, so show it where the files are. If they are spread over several folders, add them all. No files are moved or changed.')]
  if(seen.unknown.length)parts.push(el('p','These have no TMDB ID in '+name+'. They will not be imported. Use Library Import afterwards to choose the right match and add them:'),list(seen.unknown))
  if(seen.lookups)parts.push(el('p','This version of Sonarr has no TMDB IDs. Slayarr looks them up at TMDB during the import, which takes about a second for each series. Series that TMDB does not find are left out, and you can add them with Library Import.'))
  if(seen.lookups&&!(await api('options')).tmdb)return popup('Import from '+name,...parts,el('p','Save a TMDB key first, then import again.','warning'),actions(button('Enter TMDB key',()=>go('Setup','tmdb'),'primary')))
  parts.push(el('p','Settings and titles that are in both are replaced by those of '+name+'. Slayarr makes a backup of itself first.'))
  const labels=(await api('tags')).map(t=>t.title),picked=seen.roots.map(()=>[])
  let count=0
  const f=form([],'Import',async d=>{
   const chosen=picked.map(own=>own.map(n=>({folder:d['folder'+n].trim().replace(/\/+$/,''),tags:d['tags'+n]})).filter(x=>x.folder))
   // A mistake is told here, where it can be corrected.
   for(const {folder,tags} of chosen.flat()){
    const at=folder.lastIndexOf('/')+1,{directories}=await api('filesystem',{path:folder.slice(0,at)})
    if(!/^media\/./.test(folder)||!directories.some(x=>x.name===folder.slice(at)))throw Error('There is no folder '+folder+'. Choose a folder inside media')
    if(tags.split(',').some(t=>!/^[a-z0-9-]*$/i.test(t.trim())))throw Error('Tags can only have letters, digits and hyphens')
   }
   const before=await api('import-progress')
   if(before.running)throw Error('An import is already running. Wait until it is done.')
   await finish(await watch(name,before.number,send(Object.fromEntries(seen.roots.map((r,i)=>[r.path,JSON.stringify(chosen[i])])))))
  })
  seen.roots.forEach((r,i)=>{
   const places=el('div')
   const add=()=>{
    const n=count++,first=!picked[i].length;picked[i].push(n)
    const row=block('importplace',...form([['folder'+n,'Folder in Slayarr','','folder',first&&r.titles>0,{browse:true}],['tags'+n,'Tags for its titles, separated by commas']]).children)
    if(!first)row.append(button('Remove',()=>{picked[i].splice(picked[i].indexOf(n),1);row.remove()}))
    places.append(row);suggestTags(row.querySelector('[name=tags'+n+']'),labels)
   }
   add()
   f.lastChild.before(raw(el('h3','Where are the files of '+r.path+'?')),el('small',r.titles+(seen.app==='sonarr'?' series':r.titles===1?' film':' films')),places,actions(button('Add another folder',add)))
  })
  popup('Import from '+name,...parts,f)
 }
 const now=await api('import-progress')
 if(now.running)return finish(await watch('Radarr or Sonarr',now.number))
 const running=form([['address','Address',otherAddress,'url',true,{help:'With its port and URL base, such as http://192.168.1.10:7878'}],['key','API key','','password',true,{help:'In Radarr or Sonarr under Settings, General. It is only used for this import and not saved.'}]],'Connect',async d=>{await choose(params=>api('import-server',{...params,...d}),false);otherAddress=d.address.replace(/:(7878|8989)(?=\/|$)/,(all,port)=>port==='7878'?':8989':':7878')})
 const pick=form([['file','Backup file (.zip)','','file',true]],'Next',d=>choose(params=>upload(d.file,params),true))
 popup('Import from Radarr or Sonarr',
  el('h3','From a running installation'),el('p','Nothing is changed there. Radarr and Sonarr keep their saved passwords and keys to themselves, so download clients and indexers that need one are imported switched off until you enter it.'),running,
  el('h3','From a backup'),el('p','A backup also has the passwords and keys. Make it in Radarr or Sonarr under System, Backup, and choose the downloaded file here.'),pick)
}
