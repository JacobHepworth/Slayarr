let posterQueue=Promise.resolve(),posterResume=0
const posterObserver=new IntersectionObserver(entries=>{
 for(const entry of entries){
  if(!entry.isIntersecting)continue
  posterObserver.unobserve(entry.target);posterLine.push(entry.target)
 }
 nextPosters()
})
// Posters that Slayarr has saved come several at a time. The others wait in line for TMDB, one after another.
const posterLine=[]
let posterLanes=0
function nextPosters(){
 while(posterLanes<4&&posterLine.length){
  const img=posterLine.shift();posterLanes++
  savedPoster(img).catch(()=>false).then(done=>{posterLanes--;if(!done)fetchPoster(img);nextPosters()})
 }
}
async function savedPoster(img){
 if(!img.isConnected)return true
 const res=await fetch(BASE+'/thumbnail'+img.dataset.poster,{headers:{'X-Slayarr':'1'},redirect:'error'})
 if(res.status!==200)return false
 showPoster(img,await res.blob());return true
}
function showPoster(img,data){
 const url=URL.createObjectURL(data)
 img.onload=()=>URL.revokeObjectURL(url);img.onerror=()=>{URL.revokeObjectURL(url);img.remove()};img.src=url
}
function fetchPoster(img){
 posterQueue=posterQueue.then(async()=>{
  if(!img.isConnected)return
  // While TMDB is paused, the poster waits and asks again.
  const later=()=>setTimeout(()=>{if(img.isConnected)posterObserver.observe(img)},Math.max(1000,posterResume-Date.now()))
  if(Date.now()<posterResume)return later()
  const response=await fetch(BASE+'/thumbnail'+img.dataset.poster,{method:'POST',headers:{'X-Slayarr':'1'},redirect:'error'})
  if(response.status===429){posterResume=Date.now()+1000*(Number(response.headers.get('Retry-After'))||900);return later()}
  if(!response.ok||!img.isConnected)return
  showPoster(img,await response.blob())
 }).catch(()=>img.remove())
}
function poster(i){
 const frame=block('poster',icon(i.kind==='series'?'Series':'Movies'))
 if(/^\/[A-Za-z0-9_-]+\.(jpg|png|webp)$/.test(i.poster||'')){
  const img=el('img');img.loading='lazy';img.alt='';img.referrerPolicy='no-referrer'
  img.dataset.poster=i.poster
  img.onerror=()=>img.remove();frame.append(img);posterObserver.observe(img)
 }
 return frame
}
function metadataPanel(m,showOverview=false){
 const d=block('metainfo')
 if(m.poster)d.append(poster(m))
 const panel=block('rowtext')
 if(m.genres?.length)panel.append(el('strong',m.genres.join(' · ')))
 panel.append(el('p',[m.language,m.certification,m.runtime?runtime(m.runtime):'',m.status].filter(Boolean).join(' • ')))
 if(showOverview&&m.summary)panel.append(el('p',m.summary))
 if(m.cast?.length)panel.append(el('strong','Cast'),el('p',m.cast.slice(0,6).map(c=>c.name+(c.role?' ('+c.role+')':'')).join(', ')))
 if(m.titles?.length)panel.append(el('small','Also known as '+m.titles.slice(0,5).join(' / ')))
 if(m.collection?.id)panel.append(block('bar',button(m.collection.name,()=>go('Discover','collection/'+m.collection.id))))
 d.append(panel);return d
}
async function discovery(gen){
 const [mode,id='0',number='1']=q.split('/')
 const numberPage=Number(number)
 if(!mode)return discoverFilms(gen)
 tool('View','Import Lists',()=>go('Import Lists'))
 note('Loading TMDB titles…')
 const response=await api('discover',{mode,id,page:numberPage})
 if(seq!==gen)return
 note()
 const label=response.title||(mode==='tv'?'Popular Series':'Popular Movies')
 if(['movie','tv'].includes(mode))discoverHeading(mode)
 else $('panel').append(block('homeheading',el('h1',label),mode==='collection'?button('Monitor collection',()=>popup(label,el('p','New films of this collection are added once a day.'),form([['target','Quality profile',1080,qualities],availabilityOf()],'Monitor',d=>change('monitor-collection',{...d,title:label,id})))):mode==='list'?button('Add import list',()=>addList({fields:[{name:'listId',value:id}],name:label})):el('small','TMDB')))
 const grid=block('posters')
 for(const i of response.items){
  const card=block('covercard',poster(i),el('strong',i.title),el('small',day(i.air)||'No release date'))
  card.append(i.added?badge('In library','good'):i.excluded?button('Restore',()=>change('restore-exclusion',i)):actions(button('Add',()=>addTitle(i.kind,{tmdbId:i.id,title:i.title},()=>render()),'primary'),button('Exclude',()=>change('exclude',i))))
  grid.append(card)
 }
 $('results').append(grid)
 if(numberPage>1)$('paging').append(button('Previous',()=>go('Discover',mode+'/'+id+'/'+(numberPage-1))))
 $('paging').append(el('small',numberPage+' / '+response.pages))
 if(numberPage<response.pages)$('paging').append(button('Next',()=>go('Discover',mode+'/'+id+'/'+(numberPage+1))))
}
// Settings of a connection or import list, as inputs. `read` gives them back in the form the server expects.
// `act` asks the server for the choices of a field, or to sign in somewhere.
function providerFields(fields,act){
 const nodes=[],readers=[]
 for(const f of fields){
  if(f.hidden==='hidden'){const x=el('input');x.type='hidden';x.value=f.value??'';nodes.push({name:f.name,node:x,input:x,field:f});readers.push(()=>({name:f.name,value:x.value}));continue}
  if(f.hidden&&!f.value)continue
  let x,read=()=>x.value
  if(f.type==='oAuth'){const b=button(f.label,()=>signIn(act,named));b.type='button';nodes.push({name:f.name,node:actions(b),field:f});continue}
  if(f.type==='checkbox'){x=el('input');x.type='checkbox';x.checked=!!f.value;read=()=>x.checked}
  else if(Array.isArray(f.value)&&f.selectOptions){
   x=el('div','','checks')
   for(const o of f.selectOptions){const l=el('label',o.name),b=el('input');b.type='checkbox';b.value=o.value;b.checked=f.value.includes(o.value);l.prepend(b);x.append(l)}
   read=()=>[...x.querySelectorAll('input:checked')].map(b=>Number(b.value))
  }
  else if(f.type==='select'&&f.selectOptionsProviderAction&&!Array.isArray(f.value)){x=select([['',f.value?String(f.value):'Not chosen']],'');read=()=>x.given?x.value:f.value||''}
  else if(f.selectOptions)x=select([...(f.placeholder?[['',f.placeholder]]:[]),...f.selectOptions.map(o=>[o.value,o.name])],f.value??'')
  else if(f.type==='keyValueList'){x=el('textarea');x.placeholder='Name: value';x.value=(f.value||[]).map(p=>p.key+': '+p.value).join('\n')}
  else{x=el('input');x.type={password:'password',number:'number',url:'url'}[f.type]||'text';x.value=Array.isArray(f.value)?f.value.join(', '):f.value??'';if(x.type==='password')x.autocomplete='new-password'}
  const l=el(x.tagName==='DIV'?'div':'label',f.label);if(x.tagName==='DIV')l.className='field';if(x.name!==undefined)x.name=f.name;l.append(x);explain(l,{help:f.helpText,warn:f.helpTextWarning,link:f.helpLink,advanced:f.advanced})
  if(f.selectOptionsProviderAction&&act){const b=button('Look up',()=>choices(f,x,act,named));b.type='button';l.append(b)}
  nodes.push({name:f.name,node:l,input:x,field:f});readers.push(()=>({name:f.name,value:read()}))
 }
 return {nodes,tools:fields.some(f=>f.advanced)?[advancedButton()]:[],read:()=>readers.map(r=>r()).filter(Boolean)}
 function named(name){return nodes.find(n=>n.name===name||n.name.endsWith('.'+name))?.input}
}
async function choices(f,x,act,named){
 const all=(await act(f.selectOptionsProviderAction)).options||[]
 if(!all.length)return note('Nothing found. Check the settings above and whether you are signed in.')
 if(f.type==='select'&&!Array.isArray(f.value)){
  x.replaceChildren(...all.map((o,i)=>{const e=el('option',o.name+(o.hint?' • '+o.hint:''));e.value=o.additionalProperties?i:o.value;return e}))
  if(!all[0].additionalProperties){x.given=true;return}
  const pick=()=>{for(const [name,value] of Object.entries(all[x.value]?.additionalProperties||{})){const i=named(name);if(i)i.type==='checkbox'?i.checked=value:i.value=value}}
  x.onchange=pick;return pick()
 }
 const chosen=new Set(x.value.split(',').map(s=>s.trim()).filter(Boolean)),box=el('div','','checks')
 for(const o of all){const l=el('label',o.name),b=el('input'),id=String(o.id??o.value);b.type='checkbox';b.checked=chosen.has(id);b.onchange=()=>{b.checked?chosen.add(id):chosen.delete(id);x.value=[...chosen].join(', ')};l.prepend(b);box.append(l)}
 x.parentNode.querySelector('.checks')?.remove();x.after(box)
}
// The window opens before the first request, because browsers only allow that during a click.
async function signIn(act,named){
 const w=window.open('','_blank');if(!w)return note('Allow this page to open a window, then try again.')
 let step;try{step=await act('signIn',{callbackUrl:location.origin+BASE+'/oauth.html'});w.location=step.oauthUrl}catch(e){w.close();throw e}
 note('Finish signing in in the new window.')
 const fill=found=>{for(const [name,value] of Object.entries(found)){const i=named(name);if(i&&value)i.value=value}note('Signed in. Save to keep it.')}
 if(!step.pinId){
  const back=await new Promise(done=>{const c=new BroadcastChannel('slayarr-oauth');c.onmessage=e=>{c.close();done(e.data)}})
  return fill(await act('getOAuthToken',{...step,...back}))
 }
 for(let i=0;i<150&&document.querySelector('dialog[open]');i++){
  await new Promise(r=>setTimeout(r,2000))
  const found=await act('getOAuthToken',{pinId:step.pinId})
  if(found.authToken||found.accessToken){w.close();return fill(found)}
 }
}
async function savedFilters(gen){
 const rows=await api('filters');if(gen!==seq)return
 const active=rows.find(v=>String(v.id)===q)
 function edit(r={}){
  popup('Library filter',form([['title','Filter name',r.title,'text',true],['query','Title starts with',r.query],['kind','Type',r.kind,[['','All'],['movie','Movies'],['episode','Episodes']]],['tag','Any of these tags',r.tag],['view','Status',r.view,[['','All'],['available','Available'],['monitored','Monitored'],['unmonitored','Unmonitored'],['missing','Missing'],['wanted','Wanted'],['cutoff','Cutoff unmet']]]],'Save',v=>change('save-filter',r.id?{...v,id:r.id}:v)))
 }
 tool('Add','New Filter',()=>edit())
 if(!active){
 $('panel').append(el('h2','Saved Filters'))
 if(!rows.length)return empty('No saved filters','Save combinations of title, type, tag and monitoring status.',button('New Filter',()=>edit(),'primary'))
 return table(['Name','Type','Prefix','Tag','Status','Actions'],rows,i=>[link(i.title,()=>go('Saved Filters',String(i.id))),i.kind||'All',i.query,i.tag,i.view||'All',actions(button('Edit',()=>edit(i)),button('Remove',()=>leave('saved filter',i.title,'delete-filter',i)))])}
 tool('Edit','Edit Filter',()=>edit(active));tool('Back','All Filters',()=>go('Saved Filters'))
 $('panel').append(el('h2',active.title))
 let items=await api('filtered',{id:active.id,after});if(gen!==seq)return
 const more=items.length>50;if(more)items.pop()
 table(['Title','Type','Tag','Quality','Monitored'],items,i=>[i.kind==='episode'?link(i.title,()=>episodeWindow(i.id)):titleLink(i),i.kind,i.tag,qualityName(i.quality),button(i.monitor?'Yes':'No',()=>change('toggle',{id:i.id}))])
 pageControls(items,more)
}
