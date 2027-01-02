const $=id=>staged?.[id]||document.getElementById(id)
const paths={Heart:'M12 20s-7.5-4.7-7.5-10A4.3 4.3 0 0 1 12 7.2 4.3 4.3 0 0 1 19.500 10c0 5.300-7.500 10-7.500 10z',
Dashboard:'M3 3h7v8H3zM14 3h7v5h-7zM3 15h7v6H3zM14 12h7v9h-7z',
Library:'M3 4h4v16H3zM10 4h4v16h-4zM16 5l4-1 3 15-4 1z',
History:'M4 7a9 9 0 1 1-1 8M3 3v5h5M12 6v6l4 3',
Movies:'M2 4h20v16H2z M7 4v16M17 4v16M2 9h5m10 0h5M2 15h5m10 0h5M7 12h10',
Series:'M2 6h20v14H2z M7 2l5 4 5-4M6 10h10v6H6zM19 10v1m0 3v1',
Calendar:'M3 5h18v16H3zM3 10h18M8 3v4m8-4v4M7 14h2m3 0h2m3 0h1M7 17h2',
Activity:'M2 12h5l3-9 4 18 3-9h5',
Wanted:'M12 3a9 9 0 1 0 .01 0M12 8v5m0 3v1',
Indexers:'M3 4h18v6H3zM3 14h18v6H3zM6 7h1m2 0h1M6 17h1m2 0h1',
Search:'M10 3a7 7 0 1 0 .01 0M15 15l7 7',
Settings:'M3 6h8m4 0h6M3 12h3m4 0h11M3 18h11m4 0h3M11 4h4v4h-4zM6 10h4v4H6zM14 16h4v4h-4z',
System:'M3 3h18v14H3zM8 21h8M12 17v4M6 8l3 2-3 2M12 12h4',
Add:'M12 3v18M3 12h18',Refresh:'M20 10a8 8 0 0 0-14-4L3 9m0-6v6h6M4 14a8 8 0 0 0 14 4l3-3m0 6v-6h-6',
Import:'M12 2v13m-5-5 5 5 5-5M3 15v6h18v-6',
Sort:'M7 4v16m-4-4 4 4 4-4M14 6h7M14 12h5M14 18h3',Filter:'M3 4h18l-7 9v7l-4-2v-5z',
Edit:'M3 21l5-1L21 7l-4-4L4 16zM14 6l4 4',Check:'M4 12l5 6L20 5',Link:'M10 14a4 4 0 0 0 6 0l4-4a4 4 0 0 0-6-6l-1 1M14 10a4 4 0 0 0-6 0l-4 4a4 4 0 0 0 6 6l1-1',
View:'M3 4h18v16H3zM3 9h18M3 14h18M9 4v16',
Monitor:'M6 3h12v18l-6-5-6 5z',
Download:'M12 3v11m-4-4 4 4 4-4M4 14v6h16v-6',Pause:'M8 5v14M16 5v14',Queue:'M4 6h16M4 12h16M4 18h10',More:'M5 12h.01M12 12h.01M19 12h.01',
Ignore:'M12 3a9 9 0 1 0 .01 0M6 6l12 12',Info:'M12 3a9 9 0 1 0 .01 0M12 11v6m0-9v.5',
Premiere:'M6 4l13 8-13 8z',Finale:'M5 21V4h13l-3 4 3 4H5',Special:'M12 3l2.7 6 6.3.6-4.8 4.2 1.5 6.2-5.7-3.4L6.3 20l1.5-6.2L3 9.6 9.3 9z',Cutoff:'M12 20V6m-6 6 6-6 6 6',Warn:'M12 3 2 20h20zM12 10v4m0 3v.01',
Flag:'M5 21V4h13l-3 4 3 4H5',Bell:'M6 10a6 6 0 0 1 12 0c0 6 2 7 2 7H4s2-1 2-7M10 20a2 2 0 0 0 4 0',Requests:'M3 4h18v12H9l-6 5zM8 9h8M8 12h5',Person:'M12 4a4 4 0 1 0 .01 0M4 21c0-5 3-7 8-7s8 2 8 7',
Save:'M5 4h11l3 3v13H5zM8 4v5h7V4M8 20v-6h8v6',
Delete:'M4 7h16M9 7V4h6v3M6 7l1 14h10l1-14M10 11v6m4-6v6',
Back:'M20 12H4m7-7-7 7 7 7',Next:'M4 12h16m-7-7 7 7-7 7'}
function el(tag,text='',cls=''){let n=document.createElement(tag);n.textContent=text;n.className=cls;return n}
function icon(k){let box=el('span');box.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" aria-hidden="true"><path d="'+(paths[k]||paths.View)+'"/></svg>';return box.firstChild}
function note(t='',bad=false){let n=$('notice');if($('modal').open&&bad){n=$('problem')}n.textContent=t;n.className=bad?'error':''}
async function run(fn){try{await fn()}catch(e){if(!e.quiet)note(e.message,true)}}
function button(label,fn,cls='',glyph=''){let b=el('button',label,cls);b.type='button';b.onclick=()=>run(async()=>{b.disabled=true;try{await fn()}finally{b.disabled=false}});if(glyph){b.prepend(icon(glyph));b.title=label}return b}
function tool(k,text,fn,cls){$('tools').append(button(tr(text),fn,cls,k))}
function actions(...nodes){let d=el('div','','actions');d.append(...nodes);return d}
function badge(t,c=''){return el('span',t,'badge '+c)}
function link(text,fn){let a=el('a',text);a.href='#';a.onclick=e=>{if((e.ctrlKey||e.metaKey)&&a.getAttribute('href')!=='#')return;e.preventDefault();run(fn)};return a}
function rowOf(row,headers,cells){cells.forEach((c,j)=>{let td=row.insertCell();if(typeof headers[j]==='string')td.dataset.label=tr(headers[j]);if(['Title','Name','Release','File','Event','Series'].includes(headers[j]))td.className='title';td.append(c??'—')});return row}
function table(headers,items,build,target=$('results')){let t=el('table'),head=t.createTHead().insertRow(),body=t.createTBody();for(let h of headers){let th=el('th');th.append(h);head.append(th)}
for(let i of items)rowOf(body.insertRow(),headers,build(i))
let div=el('div','','scroll');div.append(t);target?.append(div);return div}
function empty(title,text,action){let d=el('div','','empty');d.append(icon(parentPage()),el('h2',title),el('p',text));if(action)d.append(action);$('results').append(d)}
function popup(title,...nodes){$('back').hidden=true;$('dialogTitle').textContent=title;let problem=el('div');problem.id='problem';$('content').replaceChildren(problem,...nodes);if(!$('modal').open)$('modal').showModal();$('modal').focus();$('modal').classList.remove('wide');$('content').scrollTop=0}
// A choice between many things, as cards in named groups. What a card opens gets a way back to the choice.
// Each group is [heading, cards], and each card {name, hint, open}.
function picker(title,groups,{find='Search',intro=[]}={}){
 const again=()=>picker(title,groups,{find,intro}),body=el('div'),search=el('input')
 search.type='search';search.placeholder=find;search.ariaLabel=find
 const draw=()=>{
  const words=search.value.trim().toLowerCase(),nodes=[]
  for(const [heading,cards] of groups){
   const found=cards.filter(c=>[c.name,c.hint].join(' ').toLowerCase().includes(words))
   if(!found.length)continue
   const grid=el('div','','choicegrid')
   for(const c of found){
    const b=button('',async()=>{await c.open();$('back').onclick=again;$('back').hidden=false},'choice')
    b.append(el('strong',c.name));if(c.hint)b.append(el('small',c.hint))
    grid.append(b)
   }
   if(heading)nodes.push(el('h3',heading))
   nodes.push(grid)
  }
  body.replaceChildren(...nodes.length?nodes:[el('p','No matches')])
 }
 search.oninput=draw;draw()
 popup(title,...intro,...(groups.flatMap(g=>g[1]).length>8?[search]:[]),body)
}
// The first actions of a row, with the others in a pop-up so that the row stays short.
function rowActions(title,shown,more){
 return actions(...shown,more.length>1?button('More',()=>popup(title,actions(...more))):more[0]||'')
}
startForms()
startBell()
$('menu').onclick=()=>document.body.classList.toggle('open')
window.addEventListener('pageshow',event=>{if(event.persisted)location.reload()})
$('theme').onclick=()=>popup('Theme',themePicker())
startHeader()
async function api(path,params={}){
 const options={headers:{'X-Slayarr':'1'},redirect:'error'}
 if(path!=='initialize.json'){options.method='POST';options.body=new URLSearchParams(params)}
 const res=await fetch(BASE+'/'+path,options)
 let v
 try{v=await res.json()}catch{v=undefined}
 // Somebody who may only make requests has a page of their own.
 if(v?.portal===true){location.replace(BASE+'/requests');return new Promise(()=>{})}
 // The window that opens says it all.
 if(res.status===401&&v){unlock(v);throw Object.assign(Error(v.error),{quiet:true})}
 if(v===undefined)throw Error('Slayarr returned an unexpected response (HTTP '+res.status+'). Check the server address and proxy settings.')
 if(!res.ok)throw Error(v?.error||'Slayarr request failed (HTTP '+res.status+').')
 return keepNames(v)
}
// Settings are tried before they are saved. Saving the same ones again keeps them anyway, but something new has to answer.
let refused=''
async function changeTried(path,d,fresh){
 const same=JSON.stringify([path,d]),again=refused===same
 refused=''
 try{return await change(path,{...d,test:again?0:1})}catch(e){refused=same;throw again||fresh?e:Error(e.message+' Save again to keep these settings if the service is only unavailable for now.')}
}
// One setting of a provider as a form field.
const setting=x=>{
 const label=x.label+(x.unit?' ('+x.unit+')':''),value=x.value??'',field=(label,value,type)=>[x.name,label,value,type,false,{help:x.helpText,warn:x.helpTextWarning,link:x.helpLink,advanced:x.advanced}]
 if(x.type==='checkbox')return field(label,Number(x.value),[[0,'No'],[1,'Yes']])
 if(x.selectOptions){const list=x.selectOptions.map(o=>[o.value,o.name]);return field(label,value,Array.isArray(x.value)?{many:list}:list)}
 return field(label+(Array.isArray(x.value)?' (numbers separated by commas)':''),value,['apiKey','password'].includes(x.privacy)?'password':'text')
}
// Removing always asks first, and names what goes.
function sure(what,name,more=''){return confirm('Remove the '+what+' “'+name+'”?'+(more?' '+more:''))}
function leave(what,name,path,d,more){if(sure(what,name,more))return change(path,d)}
// The last choices in a window, where the originals remember them. Each browser has its own.
function lastChoices(name){try{return JSON.parse(localStorage['last-'+name])||{}}catch{return {}}}
function keepLast(name,values){localStorage['last-'+name]=JSON.stringify({...lastChoices(name),...values})}
// One of them, unless it is no longer on offer.
function lastOf(name,key,options,value){const last=lastChoices(name)[key];return last!==undefined&&(!Array.isArray(options)||options.some(o=>String(Array.isArray(o)?o[0]:o)===String(last)))?last:value}
// A form that remembers the fields in `keys`, and starts with what they held last.
function lastingForm(name,keys,fields,label,fn){
 const f=form(fields.map(x=>keys.includes(x[0])?x.with(2,lastOf(name,x[0],x[3],x[2])):x),label,fn)
 f.addEventListener('change',e=>{if(keys.includes(e.target.name))keepLast(name,{[e.target.name]:e.target.value})})
 return f
}
async function change(path,d={}){let v=await api(path,d);$('modal').close();await render();note(v.message??(v.changes+' library changes'))}
// Pages that will join another one stand next to it until then.
const groups={Dashboard:[],Library:['Movies','Series','Add Movie','Add Series','Library Import','Discover','Collections','Statistics','Episodes','Files','Unlisted Files','Recycle Bin','Saved Filters'],Calendar:[],Activity:['Queue','History','Blocklist'],Wanted:['Missing','Cutoff Unmet'],Requests:['Users','Media Server','Request Settings'],Indexers:['Search','Indexer Statistics','Indexer History','Indexer Proxies','Applications','Sync Profiles','Indexer Flags'],Settings:['Media Management','Profiles','Quality','Custom Formats','Indexers','Download Clients','Import Lists','Connect','Metadata','Metadata Source','Tags','General','UI'],System:['Status','Tasks','Backup','Updates','Events','Log Files','Setup']}
const all=Object.entries(groups).flatMap(([k,v])=>[k,...v])
const accent={Movies:'var(--movies)',Series:'var(--series)',Indexers:'var(--indexers)',Search:'var(--indexers)'}
let page='',asked='',seq=0,q='',after='',stack=[],filter='',compact=localStorage.compact==='true'
function parentPage(){return titlePages.includes(page)?'Library':groups[page]?page:Object.keys(groups).find(k=>groups[k].includes(page))||page}
function go(name,query='',kind=''){const params=new URLSearchParams();if(query)params.set('q',query);if(kind)params.set('kind',kind);if(!mayLeave())return;history.pushState(null,'','#'+encodeURIComponent(name)+(params.size?'?'+params:''));route()}
// The page at an address of Radarr, Sonarr or Prowlarr. The name of the app in front says which part is meant.
function directPage(pathname,pages){
 const parts=pathname.toLowerCase().split('/').filter(Boolean),part={radarr:'movie',sonarr:'series',prowlarr:'indexer'}[parts[0]]||''
 if(part)parts.shift()
 if(!parts.length)return {movie:'Movies',series:'Series',indexer:'Indexers'}[part]||'Dashboard'
 const [section,child]=parts
 const lookup=key=>[...pages,'Movies','Series'].find(s=>s.toLowerCase().replaceAll(' ','')===key?.toLowerCase().replace(/[ -]/g,''))
 // For these, one page shows films and series, and the app says which of them come first.
 const both=name=>name+(['movie','series'].includes(part)?'?kind='+part:'')
 if(section==='add'&&child==='import')return both('Library Import')
 if(section==='add'&&child==='discover')return 'Discover'
 if(child==='add'||section==='add')return part==='series'||section==='series'||child==='series'?'Add Series':'Add Movie'
 if(section==='movie'&&child)return 'Movie?q=~'+child
 if(section==='series'&&child)return 'Show?q=~'+child
 if(section==='history'&&part==='indexer')return 'Indexer History'
 const own={serieseditor:'Series',seasonpass:'Series','system/backups':'Backup','system/logs':parts[3]==='update'?'Log Files?q=update':'Log Files'}
 const name=own[parts.slice(0,2).join('/')]||lookup({connect:'Connect',events:'Events',updates:'Updates'}[child])||lookup(child)||lookup(section)||'Dashboard'
 return ['Queue','History','Blocklist','Missing','Cutoff Unmet','Calendar'].includes(name)?both(name):name
}
function route(){address=location.href;let [name,p]=location.hash.slice(1).split('?');if(!name)[name,p=location.search.slice(1)]=directPage(location.pathname.slice(BASE.length),all).split('?')
else{try{name=decodeURIComponent(name)}catch{name='Dashboard'}}
// Links to pages that have another name now.
if(name==='Logs'&&/q=updates/.test(p)){name='Updates';p=''}
// Manual Import is a window over the page in front.
let opens;if(name==='Manual Import'){const v=new URLSearchParams(p);if(v.get('kind')==='auto')name='Library Import';else{opens=v.get('q')||'';name='Library';p='';history.replaceState(null,'','#Library');address=location.href}}
name={Activity:'Queue',Wanted:'Missing',Delayed:'Queue','Root Folders':'Media Management','Quality Profiles':'Profiles','Language Profiles':'Profiles',Notifications:'Connect',Preferences:'UI','Auto Tagging':'Tags','Remote Path Mappings':'Download Clients',Logs:'Log Files',Commands:'Tasks'}[name]||name
// Bulk Edit is the select mode of the library now.
selectMode=name==='Bulk Edit';if(selectMode)name='Library'
asked=new URLSearchParams(p).get('kind')||'';page=['Movies','Series'].includes(name)?'Library':[...all,...titlePages].includes(name)?name:'Dashboard';q=new URLSearchParams(p).get('q')||new URLSearchParams(p).get('term')||'';after='';stack=[];chosen.clear();filter=page==='Library'?({Movies:'movie',Series:'series'}[name]||new URLSearchParams(p).get('kind')||''):'';$('term').value=['Discover','Setup',...titlePages].includes(page)?'':q;document.body.classList.remove('open');$('modal').close();run(opens===undefined?render:async()=>{await render();await(!opens||inFolder(opens)?manualImport(opens):importDownloads([{downloadId:opens}]))})}
startSuggestions()
function nav(){
document.title=tr(page)+' • '+(prefs?.host.instanceName||'Slayarr');$('nav').replaceChildren()
document.body.style.setProperty('--accent',accent[parentPage()]||'')
showStyle()
document.body.classList.toggle('dark',currentTheme()==='dark')
markThemes();$('theme').title=$('theme').ariaLabel=tr('Switch theme')
document.body.classList.toggle('gradient',prefs?.seriesui?.headerColor==='gradient')
document.body.classList.toggle('accessible',!!prefs?.ui.enableColorImpairedMode)
document.documentElement.lang=prefs?.locale||'en'

$('term').placeholder=tr('Search movies and series')
document.body.classList.toggle('compact',compact);showAdvanced()
for(let [k,children] of Object.entries(groups)){
let a=link(tr(k),()=>go(k));a.prepend(icon(k));a.href='#'+k;let active=parentPage()===k;a.className=active?'current':'';a.append(signBeside(k,active&&children.length));$('nav').append(a)
if(active)for(let sub of children){let b=link(tr(sub),()=>go(sub));b.href='#'+encodeURIComponent(sub);b.className='sub'+(page===sub||page==='Library'&&filter&&sub===(filter==='movie'?'Movies':'Series')?' current':'');b.append(signBeside(sub,true));$('nav').append(b)}
}}
function select(values,value,fn){let s=el('select');for(let x of values){let [v,label]=Array.isArray(x)?x:[x,x];s.add(new Option(label,v))}s.value=String(value);if(fn)s.onchange=()=>run(()=>fn(s.value));return s}
// Profiles as [id, name] choices, and the name of every exact quality.
const qualities=[],qualityNames=new Map()
async function loadQualities(){const d=await api('quality-names');qualities.splice(0,Infinity,...d.profiles);qualityNames.clear();for(const [id,name] of d.qualities)qualityNames.set(id,name)}
const profileName=id=>qualities.find(q=>q[0]===id)?.[1]||'Profile '+id
const qualityName=id=>id<0?'Missing':qualityNames.get(id)||'Unknown'
const qualityBadge=i=>badge(qualityName(i.quality),i.quality<0?'bad':i.unmet?'blue':'good')
let folderLists=0
// Folders of the system, which hold no downloads.
const systemFolders=/^(?:app|bin|boot|dev|etc|lib\d*|proc|root|run|sbin|sys|usr|var)$/
// A window with the folders that exist. A name opens a folder, and Choose takes it. `pick` gets its path, `then` follows once
// the window is closed. With `anywhere`, folders outside media are there, too.
function chooseFolder(title,pick,{anywhere=false,at='',then}={}){
 const body=el('div'),back=over(title,body),first=anywhere?'':'media/',read=async path=>(await api('filesystem',{path})).directories.map(x=>[x.name,path+x.name])
 const take=async path=>{await pick(path);back();await then?.(path)}
 const show=async at=>{
  const rows=at?await read(at):[...(await read('./')).filter(([name])=>['media','inbox'].includes(name)).map(([name])=>[name,name]),...(await read('/')).filter(([name])=>!systemFolders.test(name))]
  body.replaceChildren(at===first?'':actions(button('Up',()=>show(at==='media/'||at==='inbox/'||/^\/[^/]+\/$/.test(at)?first:at.replace(/[^/]+\/$/,''))),button('Use this folder',()=>take(at.slice(0,-1)))),at?raw(el('p',at)):'',
   rows.length?block('setuplist',...rows.map(([name,path])=>block('dashrow',raw(link(name,()=>show(path+'/'))),button('Choose',()=>take(path))))):el('p',at==='media/'?'There is no folder inside media yet. Make one on your computer, in the folder that docker-compose.yml names for media under volumes, then open this window again.':'There are no folders in here.'))
 }
 return show(at||first)
}
// The same for a field of a form.
function pickFolder(input,anywhere){
 const typed=input.value.trim()
 return chooseFolder('Choose Folder',()=>{},{anywhere,at:!anywhere&&/^media\/.*\//.test(typed)?typed.slice(0,typed.lastIndexOf('/')+1):'',then:path=>{input.value=path;input.dispatchEvent(new Event('input',{bubbles:true}));input.focus()}})
}
// Adds a folder that holds movies or series.
const addFolder=(kind,then=render)=>chooseFolder(kind==='movie'?'Choose a folder for movies':'Choose a folder for series',path=>api('register-root',{kind,path}),{then})
const addFolderButton=(kind,style='')=>button(kind==='movie'?'Add movie folder':'Add series folder',()=>addFolder(kind),style)
// The server lists the usual folder while there is no other, even before it exists. It is only shown once it does.
const realFolders=all=>all.length===1&&all[0].id===1&&!all[0].made?[]:all
// `base` is where the suggestions start while nothing is typed.
function suggestFolders(input,base=''){
 const list=el('datalist');list.id='folders-'+ ++folderLists;input.setAttribute('list',list.id);input.autocomplete='off'
 let shown
 const load=()=>{const at=input.value.slice(0,input.value.lastIndexOf('/')+1)||base;if(at===shown)return;shown=at
  api('filesystem',{path:at}).then(d=>{if(at===shown)list.replaceChildren(...d.directories.map(x=>{const o=el('option');o.value=/^\/|^$/.test(at)?x.path:at+x.name+'/';return o}))}).catch(()=>{shown=null})}
 input.addEventListener('focus',load);input.addEventListener('input',load)
 return list
}
function form(fields,label,fn){let f=el('form','','fields'),into=f
for(const field of fields){
// A text starts a part of the form with that heading. One in a list starts a part that is folded away.
if(!Array.isArray(field)){into=f;f.append(el('h3',field));continue}
if(field.length===1){into=el('details','','fold');into.append(el('summary',field[0]));f.append(into);continue}
let [name,caption,value='',type='text',required=false,more]=field
let l=el('label',caption),listed=type.many||type
// A saved value that is no longer on offer stays selected, so that saving the form doesn't change it.
if(Array.isArray(listed)&&listed.length)listed=[...listed,...(type.many?value:[value??'']).filter(v=>v!==''&&!listed.some(o=>String(Array.isArray(o)?o[0]:o)===String(v))).map(v=>[v,String(v)])]
let x=Array.isArray(listed)?select(listed,type.many?'':value):el(type==='textarea'?'textarea':'input')
if(type.many){x.multiple=true;for(const o of x.options)o.selected=value.map(String).includes(o.value)}
else if(type==='textarea')x.value=value
else if(!Array.isArray(type)){x.type=type;x.value=value;if(type==='folder'){x.type='text';l.append(suggestFolders(x,more?.browse===true?'media/':''))}}
x.name=name;x.required=required;for(const k of ['min','max','step'])if(more?.[k]!==undefined)x[k]=more[k]
if(more?.browse){if(more.browse===true)x.placeholder='media/…';l.append(block('withbutton',x,button('Browse',()=>pickFolder(x,more.browse==='anywhere'))))}else l.append(x)
into.append(explain(l,more))}
// Without a label, the page has the button.
let b=el('button',label,'primary');if(label)f.append(actions(...f.querySelector('.extra')?[advancedButton()]:[],b))
f.addEventListener('invalid',e=>{const fold=e.target.closest('details');if(fold)fold.open=true;if(e.target.closest('.extra'))setAdvanced(true)},true)
f.read=()=>{const d=Object.fromEntries(new FormData(f));for(const s of f.querySelectorAll('select[multiple]'))d[s.name]=[...s.selectedOptions].map(o=>o.value).join();return d}
f.onsubmit=e=>{e.preventDefault();run(async()=>{b.disabled=true;try{await fn(f.read())}finally{b.disabled=false}})};return f}
const availability=['minimum','Minimum availability','released',[['announced','Announced'],['inCinemas','In cinemas'],['released','Released']]]
const availabilityOf=v=>availability.with(2,v==='tba'?'announced':v||'released')
async function manual(i={}){if(i.id&&i.kind==='movie')return editTitle(i);popup(i.id?'Edit '+i.title:'Monitor title',asking(form([...(i.id?[]:[['title','Title with year or S01E01','','text',true],['kind','Type',['Episodes','Add Series'].includes(page)?'episode':'movie',[['movie','Movie'],['episode','Episode']]]]),['target','Quality profile',i.target||1080,qualities],['air','Release date',i.air||'','date'],['tag','Tags, separated by commas',i.tag||''],...(i.id?[]:[availability])],'Save',d=>change('save',i.id?{...d,id:i.id,title:i.title,kind:i.kind}:d))))}
function season(){popup('Add season',form([['title','Series','','text',true],['season','Season',1,'number',true],['episodes','Episode count',10,'number',true],['target','Quality profile',1080,qualities]],'Add episodes',d=>change('season',d)))}
async function previewRenames(ids){
 if(!ids.length)throw Error('Select files first')
 const plans=await api('preview-renames',{ids:ids.join(',')})
 const files=plans.flatMap(p=>[p,...p.companions])
 const changed=files.filter(x=>x.existingPath!==x.newPath)
 const rows=table(['Current path','Proposed path','Includes'],files,x=>[x.existingPath,x.newPath,x.mediaIds?(x.episodeNumbers.length?'Episodes '+x.episodeNumbers.join(', '):'Movie'):'Related file'],null)
 popup('Review file names',el('p',changed.length?changed.length+' files will be renamed in place. Shared files include all listed episodes.':'All names match your preferences.'),rows,actions(button('Naming settings',()=>go('Media Management')),changed.length?button('Apply changes',()=>change('apply-renames',{plans:JSON.stringify(plans)}),'primary'):''))
}
function plain(s){return (s||'').replace(/<[^>]*>/g,' ').trim()}
function searchbar(placeholder,fn){let f=el('form','','bar'),x=el('input');x.placeholder=placeholder;x.value=q;x.required=true;f.append(x,el('button','Search','primary'));f.onsubmit=e=>{e.preventDefault();run(()=>fn(x.value.trim()))};$('panel').append(f)}
function displayTools(){tool('View',compact?'Table':'Compact',()=>{compact=!compact;localStorage.compact=compact;return render()},'push')}
function scan(){return change('scan')}
async function library(gen){
let ep=page==='Episodes',view=filter||(ep?'episode':page==='Missing'?'missing':page==='Cutoff Unmet'?'cutoff':'wanted')
tool('Refresh','Refresh & Scan',scan);tool('Add','Add New',()=>go('Add Series'));tool('Import','Manual Import',()=>manualImport())
let chosen=new Set()
tool('Edit','Rename Selected',()=>previewRenames([...chosen]))
tool('View','Quality Profile',()=>assignQuality([...chosen]))
tool('Edit','Edit Selected',()=>{if(!chosen.size)throw Error('Select titles first');popup('Edit '+chosen.size+' titles',form([['action','Change','monitor',[['monitor','Monitor'],['ignore','Unmonitor'],['add','Add tags'],['remove','Remove tags'],['replace','Replace tags'],...qualities]],['tag','Tags, separated by commas']],'Apply',d=>change('bulk',{...d,ids:[...chosen].join(',')})))})
displayTools()
let s=select([['','Default'],['movie','Movies'],['episode','Episodes'],['wanted','Wanted'],['missing','Missing'],['cutoff','Cutoff Unmet']],filter,v=>{filter=v;after='';stack=[];return render()});s.title='Filter';$('tools').append(s)
if(q)$('panel').append(el('h2','Library results for “'+q+'”'),button('Clear search',()=>go(page)))
let rows=await api('list',{view,q,after});if(gen!==seq)return
if(!rows.length)return empty(q?'No matching titles':ep?'No episodes yet':'Nothing wanted',ep?'Add a title or scan your media folder.':'No monitored titles match this filter.',button('Add manually',()=>manual(),'primary'))
let more=rows.length>50;if(more)rows.pop()
let master=el('input');master.type='checkbox';master.ariaLabel='Select page';master.onchange=()=>document.querySelectorAll('tbody input').forEach(x=>{x.checked=master.checked;x.onchange()})
table([master,'','Title','Release','Quality','Status','Tags','Actions'],rows,i=>{
let cb=el('input');cb.type='checkbox';cb.ariaLabel=i.title;cb.onchange=()=>cb.checked?chosen.add(i.id):chosen.delete(i.id)
let m=button('',()=>change('toggle',{id:i.id}),'','Monitor');m.title=i.monitor?'Monitored':'Unmonitored';m.style.color=i.monitor?'var(--link)':'var(--muted)'
return [cb,m,i.kind==='episode'?link(i.title,()=>episodeWindow(i.id)):titleLink(i),day(i.air)||'—',profileName(i.target),qualityBadge(i),i.tag||'',actions(button('',()=>searchTitle(i),'','Search'),button('',()=>manual(i),'','Edit'))]})
if(stack.length)$('paging').append(button('Previous',()=>{after=stack.pop();return render()}))
$('paging').append(el('small',rows.length+' titles • Page '+(stack.length+1)))
if(more)$('paging').append(button('Next',()=>{stack.push(after);after=rows.at(-1).key;return render()}))
}
// Another site opens in a tab of its own.
function siteLink(text,address){const a=el('a',text,'button');a.href=address+encodeURIComponent(q);a.target='_blank';a.rel='noopener noreferrer';return a}
function size(n){if(n==null)return '—';const k=Math.min(4,Math.floor(Math.log(Math.max(1,n))/Math.log(1024)));return (n/1024**k).toFixed(k?1:0)+' '+['B','KiB','MiB','GiB','TiB'][k]}
async function search(gen){
searchbar('Search all enabled indexers',t=>go('Search',t));tool('Indexers','Indexers',()=>go('Indexers'))
const sources=await api('metrics');if(gen!==seq)return
const opts=block('bar'),source=select([['','All indexers'],...sources.map(i=>[i.id,i.title])],sessionStorage.srcId||''),mode=select([['search','General'],['movie','Movies'],['tvsearch','TV'],['music','Music'],['book','Books']],sessionStorage.searchType||'search')
source.onchange=()=>sessionStorage.srcId=source.value
mode.onchange=()=>sessionStorage.searchType=mode.value
const cats=el('input');cats.placeholder='Categories (IDs)';cats.value=sessionStorage.categories||'';cats.oninput=()=>sessionStorage.categories=cats.value
opts.append(source,mode,cats,button('Apply',render));$('panel').append(opts)
if(!q)return
note('Searching…');let r=await api('search',{title:q,t:mode.value,cat:cats.value,indexerIds:source.value});if(gen!==seq)return
note([...r.errors.length?['Failed indexers • '+r.errors.join(', ')]:[],...r.limited.length?['Query limit reached • '+r.limited.join(', ')]:[],...r.errors.length?[]:[r.items.length+' releases']].join(' • '),!!(r.errors.length||r.limited.length))
table(['Release','Indexer','Category','Flags','Seeders','Quality','Size','Automatic match','Action'],r.items,i=>[i.title,i.source,i.category||'—',i.flags||'—',i.seeders??'—',qualityName(i.quality),size(i.bytes),block('rowtext',i.match?el('span',i.match):'',i.reason?el('small',i.reason):badge('Score '+i.score+' · Formats '+i.customFormatScore+(i.delay?' · '+i.delay+' min':''),'good')),button('Grab',()=>grabFound(i))])
}
// Sends a release at once. The server asks back when something speaks against it.
async function grabFound(i){
let r=await api('grab',{id:i.id})
if(r.ask){if(!confirm(r.ask+'. Grab it anyway?'))return;r=await api('grab',{id:i.id,force:1})}
note(r.message)
}
function importDefinitions(){
 const pick=el('input');pick.type='file';pick.multiple=true;pick.accept='.yml,.yaml'
 pick.onchange=()=>run(async()=>{
  const failed=[];let done=0
  for(const file of pick.files){
   try{await api('import-definition',{body:await file.text()});done++}catch(e){failed.push(file.name+': '+e.message)}
   note('Imported '+done+' of '+pick.files.length)
  }
  await indexer();note('Imported '+done+' of '+pick.files.length+(failed.length?' • '+failed.slice(0,5).join(' • '):''),!!failed.length)
 })
 pick.click()
}
async function manageDefinitions(){
 const rows=await api('definitions')
 popup('Tracker definitions',el('p','Import a newer file to update a definition, or switch on daily updates in Settings → Indexers.'),table(['Name','Indexers','Actions'],rows,d=>[d.name,d.used,button('Remove',async()=>{if(!sure('tracker definition',d.name))return;await api('remove-definition',{id:d.id});await manageDefinitions()})],null))
}
async function indexers(gen){
if(page==='Indexer History'){let events=await api('indexer-history');if(gen!==seq)return;tool('Refresh','Refresh',render);return table(['Date','Name','Mode','Status','Results','Time'],events,i=>[when(i.date),i.title,i.mode,i.ok?badge('OK','good'):badge('Failed','bad'),i.hits,i.elapsed+' ms'])}
const rows=await api('metrics');if(gen!==seq)return
if(!rows.length)return empty('No indexers configured','Add an indexer to search for releases.',button('Add Indexer',indexer,'primary'))
if(page==='Indexer Statistics')return table(['Name','Queries','Failures','Results','Average','Last request'],rows,i=>[i.title,i.calls,i.failed,i.results,i.ms===null?'—':i.ms+' ms',when(i.last)])
}
// `quiet` draws the same page again because something changed.
async function render(quiet){
staged=null;redraw=undefined
clearTimeout(dashboardTimer);posterObserver.disconnect();let gen=++seq;if(quiet!==true)showLoading()
try{
if(!prefs){const data=await api('initialize.json');if(gen!==seq)return;prefs=data.preferences;countRequests();readBell();signsIn=!!data.signedIn;pageVersion=data.version;document.querySelector('#side footer').textContent=data.instanceName+' • '+data.version}await loadQualities();if(gen!==seq)return;listen();if(!linked)readSigns();keepDrafts();if(quiet===true)stage();else{behind=false;nav();note();for(let k of pageParts)$(k).replaceChildren()}
let fn=({Requests:requestsPage,Users:peoplePage,'Media Server':mediaServerPage,'Request Settings':requestSettings,'Recycle Bin':recyclePage,'Media Management':mediaManagement,'Indexer Proxies':proxyPage,'Metadata':metadataPage,'Applications':applicationsPage,'Search':search,'Updates':updatesPage,'Log Files':logFilesPage,'Unlisted Files':unlisted,'Profiles':profilesPage,'Quality':qualityPage,'Sync Profiles':profilePage,'Indexer Flags':flagPage,'Files':fileBrowser,'Indexers':indexersPage,'Download Clients':clientsPage,'Saved Filters':savedFilters,'Queue':queuePage,'History':historyPage,'Blocklist':blocklistPage,'Missing':wantedPage,'Cutoff Unmet':wantedPage,'Tags':tagsPage,'Connect':connectPage,'Metadata Source':metadataSourcePage,'General':generalPage,'UI':uiPage,'Custom Formats':formatsPage,'Discover':discovery,'Collections':collectionsPage,'Import Lists':listsPage,'Add Movie':addPage,'Add Series':addPage,Setup:setupPage,Dashboard:dashboard,Library:mergedLibrary,Episodes:library,'Library Import':libraryImport,Calendar:calendar,Movie:titlePage,Show:titlePage,Status:statusPage,System:statusPage,Tasks:tasksPage,Backup:backupPage,Events:eventsPage,Statistics:statisticsPage})[page]||({Indexers:indexers,Settings:settingsHome})[parentPage()]
await fn(gen);if(quiet===true&&gen===seq)unveil()
}finally{if(gen===seq){staged=null;hideLoading()}}
}
backToPage()
route()
