// The request page. It finds titles, sends requests and shows how they are getting on. Everything it may do is in
// requests.rs, under /portal/.
const $=id=>document.getElementById(id)
const glyphs={movie:'M2 4h20v16H2z M7 4v16M17 4v16M2 9h5m10 0h5M2 15h5m10 0h5M7 12h10',series:'M2 6h20v14H2z M7 2l5 4 5-4M6 10h10v6H6zM19 10v1m0 3v1'}
const pages=['Discover','Library','My Requests']
const states={available:['Available','good'],partial:['Partly available','blue'],downloading:['Downloading','blue'],approved:['Wanted',''],requested:['Requested',''],pending:['Waiting for approval',''],declined:['Declined','bad'],resolved:['Resolved','good']}
const problems=[['video','The picture'],['audio','The sound'],['subtitles','The subtitles'],['other','Something else']]
let me=null,page='Discover',q='',seq=0

function el(tag,text='',cls=''){const n=document.createElement(tag);n.textContent=text;n.className=cls;return n}
function block(cls,...nodes){const d=el('div','',cls);d.append(...nodes);return d}
function note(text='',bad=false){const n=bad&&$('modal').open?$('problem'):$('notice');n.textContent=text;n.className=bad?'error':''}
async function run(fn){try{await fn()}catch(e){if(!e.quiet)note(e.message,true)}}
function button(label,fn,cls=''){const b=el('button',label,cls);b.type='button';b.onclick=()=>run(async()=>{b.disabled=true;try{await fn()}finally{b.disabled=false}});return b}
function badge(state,words){const [text,cls]=states[state]||[state,''];return el('span',words||text,'badge '+cls)}
function popup(title,...nodes){$('dialogTitle').textContent=title;const problem=el('div');problem.id='problem';$('content').replaceChildren(problem,...nodes);if(!$('modal').open)$('modal').showModal();$('content').scrollTop=0}
async function send(path,params){
 const res=await fetch(BASE+'/'+path,{method:'POST',headers:{'X-Slayarr':'1'},body:new URLSearchParams(params),redirect:'error'})
 let v;try{v=await res.json()}catch{throw Error('Slayarr returned an unexpected response (HTTP '+res.status+').')}
 // The window that opens says it all.
 if(res.status===401){signIn(v);throw Object.assign(Error(v.error),{quiet:true})}
 if(!res.ok)throw Error(v.error||'The request failed (HTTP '+res.status+').')
 return v
}
const ask=(route,params={})=>send('portal/'+route,params)
// Fields are [name, label, type or choices, required].
function form(fields,label,fn,...before){
 const f=el('form','','fields');f.append(...before)
 for(const [name,caption,type='text',required=false] of fields){
  const l=el('label',caption);let x
  if(Array.isArray(type)){x=el('select');for(const [value,text] of type){const o=el('option',text);o.value=value;x.append(o)}}
  else if(type==='long'){x=el('textarea');x.setAttribute('maxlength','500')}
  else{x=el('input');x.type=type;if(type==='password')x.autocomplete=name==='password'&&fields.length>2&&fields[0][0]==='current'?'new-password':'current-password'}
  x.name=name;x.required=required;l.append(x);f.append(l)
 }
 const b=el('button',label,'primary');f.append(block('actions',b))
 f.onsubmit=e=>{e.preventDefault();run(async()=>{b.disabled=true;try{await fn(Object.fromEntries(new FormData(f)),f)}finally{b.disabled=false}})}
 return f
}
function signIn(v={}){
 // Without an administrator there is nobody to answer yet.
 if(v.first&&!v.account)return location.replace(BASE+'/login')
 const other=[]
 if(v.server?.kind==='plex'){const a=el('a','Sign in with Plex');a.href=BASE+'/login/plex?rememberMe=true';other.push(a)}
 if(v.sso){const a=el('a','Sign in with '+v.sso);a.href=BASE+'/login/sso?rememberMe=true';other.push(a)}
 const full=el('a','Administrator sign-in');full.href=BASE+'/login';other.push(full)
 popup('Sign in to Slayarr',...v.server&&v.server.kind!=='plex'?[el('p','Your Jellyfin account works here.')]:[],form([['username','Username','text',true],['password','Password','password',true],['rememberMe','Remember me',[['true','For a week after each visit'],['','Until the browser closes']]]],'Sign in',async d=>{await send('login',d);$('modal').close();await start()}),block('actions',...other))
}

let resume=0,queue=Promise.resolve()
const watcher=new IntersectionObserver(entries=>{
 for(const {isIntersecting,target} of entries){
  if(!isIntersecting)continue
  watcher.unobserve(target);posterLine.push(target)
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
 queue=queue.then(async()=>{
  if(!img.isConnected)return
  // While TMDB is paused, the picture waits and asks again.
  const later=()=>setTimeout(()=>{if(img.isConnected)watcher.observe(img)},Math.max(1000,resume-Date.now()))
  if(Date.now()<resume)return later()
  const res=await fetch(BASE+'/thumbnail'+img.dataset.poster,{method:'POST',headers:{'X-Slayarr':'1'},redirect:'error'})
  if(res.status===429){resume=Date.now()+1000*(Number(res.headers.get('Retry-After'))||900);return later()}
  if(!res.ok||!img.isConnected)return
  showPoster(img,await res.blob())
 }).catch(()=>img.remove())
}
function poster(i){
 const frame=block('poster'),box=el('span')
 box.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" aria-hidden="true"><path d="'+glyphs[i.kind]+'"/></svg>'
 frame.append(box.firstChild)
 if(/^\/[A-Za-z0-9_-]+\.(jpg|png|webp)$/.test(i.poster||'')){const img=el('img');img.alt='';img.dataset.poster=i.poster;img.onerror=()=>img.remove();frame.append(img);watcher.observe(img)}
 return frame
}
const kindName=kind=>kind==='series'?'Series':'Movie'
const seasonName=n=>n===0?'Specials':'Season '+n
// Whether a title is out, and from when it can be downloaded once somebody has asked for it.
const day=text=>new Date(text+'T12:00').toLocaleDateString([],{day:'numeric',month:'short',year:'numeric'})
const phaseWords=x=>!x?'':x.phase==='upcoming'?x.day?'Coming '+day(x.day):'Not released yet':{cinemas:'In cinemas',new:'New release'}[x.phase]||'Released'
const later=x=>x&&!(x.download&&x.download<=new Date().toISOString().slice(0,10))
function plan(x,state){
 if(!x||!['','requested','pending','approved'].includes(state))return ''
 if(!later(x))return state==='approved'&&!x.automatic?'It can be downloaded now. An administrator starts the download.':''
 const from=x.download?'Can '+(x.estimated?'probably ':'')+'be downloaded from '+day(x.download)+'.':'Nobody knows yet when it can be downloaded.'
 return state?from+(x.automatic?' Slayarr downloads it then'+(state==='approved'?'.':', if the request is approved.'):' An administrator starts the download then.'):from
}
function card(i){
 const b=button('',()=>show(i),'covercard')
 b.append(poster(i),el('strong',i.title),el('small',[i.year,kindName(i.kind),phaseWords(i.release)].filter(Boolean).join(' · ')))
 if(i.state)b.append(badge(i.state))
 return b
}
function empty(title,text){$('results').append(block('empty',el('h2',title),el('p',text)))}
// Cards with a button for the next page.
function cards(load,none,further='Show more'){
 const grid=block('posters');$('results').append(grid)
 let n=0
 const more=button(further,()=>next())
 const next=async()=>{
  const now=seq,v=await load(++n);if(now!==seq)return
  grid.append(...v.items.map(card))
  if(n===1&&!v.items.length)empty(...none)
  else if(!v.items.length)note('Nothing more was found.')
  $('paging').replaceChildren(...v.more?[more]:[])
 }
 return next()
}
function tabs(choices,chosen,fn){
 const d=block('tabs');d.setAttribute('role','tablist')
 for(const [value,text] of choices){const b=button(text,()=>fn(value),value===chosen?'selected':'');b.setAttribute('role','tab');b.ariaSelected=String(value===chosen);d.append(b)}
 return d
}
let mode='trending',kind='',words=''
const lacking=()=>empty('Not ready yet','The administrator still has to connect Slayarr to TMDB.')
const views={
 Discover(){
  if(!me.lookup)return lacking()
  $('panel').append(tabs([['trending','Trending'],['movie','Popular movies'],['tv','Popular series']],mode,m=>{mode=m;return render()}))
  return cards(n=>ask('discover',{mode,page:n}),['Nothing here','TMDB lists no titles at the moment.'])
 },
 Search(){
  if(!me.lookup)return lacking()
  $('panel').append(el('h1','Results for “'+q+'”'))
  return cards(n=>ask('search',{q,page:n}),['No matches','Check the spelling, or try the original title.'],'Search TMDB for more')
 },
 Library(){
  $('panel').append(tabs([['','All'],['movie','Movies'],['series','Series']],kind,k=>{kind=k;return render()}))
  const f=el('form','','bar'),x=el('input');x.type='search';x.placeholder='Filter by title';x.ariaLabel='Filter by title';x.value=words
  f.append(x,el('button','Filter'));f.onsubmit=e=>{e.preventDefault();words=x.value.trim();run(render)};$('panel').append(f)
  return cards(n=>ask('library',{kind,q:words,page:n}),['Nothing found',words?'No title in the library matches.':'The library is still empty.'])
 },
 async 'My Requests'(){
  const now=seq,{items,limits}=await ask('mine');if(now!==seq)return
  const used=[['movies','movies'],['seasons','seasons']].filter(([k])=>limits?.[k]).map(([k,word])=>limits[k].used+' of '+limits[k].limit+' '+word)
  if(used.length)$('panel').append(el('p','Asked for in the last '+(limits.days===1?'day':limits.days+' days')+': '+used.join(', ')))
  if(!items.length)return empty('No requests yet','Find a movie or series and ask for it.')
  $('results').append(...items.map(r=>{
   const text=block('rowtext',el('strong',r.title+(r.year?' ('+r.year+')':'')),el('p',wish(r)))
   if(r.note)text.append(el('p','“'+r.note+'”'))
   if(r.reply)text.append(el('p','Reply: '+r.reply))
   const ahead=plan(r.release,r.state);if(ahead)text.append(el('p',ahead))
   const side=block('actions',badge(r.state,r.state==='approved'?ahead?'Approved':'Approved, looking for it':''))
   if(r.state==='pending')side.append(button('Withdraw',async()=>{const v=await ask('withdraw',{id:r.id});await render();note(v.message)}))
   return block('asked card',poster(r),text,side)
  }))
 }
}
function wish(r){
 const part=r.season!==null?seasonName(r.season)+(r.episode!==null?' episode '+r.episode:''):r.seasons.map(seasonName).join(', ')
 const what={add:kindName(r.kind),fix:'Problem with '+(problems.find(p=>p[0]===r.problem)?.[1].toLowerCase()||'the file'),upgrade:'Better quality'}[r.action]
 return [what,part].filter(Boolean).join(' · ')
}
async function sent(params){
 const {request}=await ask('request',params)
 $('modal').close();await render()
 note(request.state==='pending'?'Request sent. You can follow it under My Requests.':plan(request.release,request.state)?'Request approved. '+plan(request.release,request.state):'Request approved. Slayarr is looking for it.')
}
const noteField=['note','Note (optional)','long']
async function show(i){
 const t=await ask('title',i.id?{kind:i.kind,id:i.id}:{kind:i.kind,tmdb:i.tmdb})
 const about=block('rowtext',el('p',[t.year,kindName(t.kind),t.runtime?t.runtime+' min':'',(t.genres||[]).join(', ')].filter(Boolean).join(' · ')),el('p',t.summary||'No description available.'))
 const ahead=[phaseWords(t.release),plan(t.release,t.state)].filter(Boolean).join('. ');if(ahead)about.append(el('p',ahead))
 if(t.state)about.append(badge(t.state,t.quality?'Available in '+t.quality:''))
 const nodes=[block('metainfo',poster(t),about)],files=t.kind==='movie'?!!t.quality:t.seasons.some(s=>s.files)
 if(files)nodes.push(block('actions',button('Report a problem',()=>report(t)),button('Ask for better quality',()=>better(t))))
 if(t.kind==='series'){
  // In the library, a season can be asked for while episodes are missing that nobody wants yet.
  const free=s=>t.id?s.open:!s.state,kept=t.seasons.filter(s=>!free(s)||s.files),open=t.seasons.filter(free)
  if(kept.length){
   const list=block('seasonlist')
   for(const s of kept){
    const d=el('details'),head=el('summary',seasonName(s.season));if(s.state)head.append(badge(s.state,s.files?s.files+' of '+s.total:''))
    const all=el('ul');all.append(...s.episodes.map(e=>el('li',[e.episode+'.',e.title||'Episode '+e.episode,e.quality?'('+e.quality+')':e.air?'('+e.air+')':''].join(' '))))
    d.append(head,all);list.append(d)
   }
   nodes.push(el('h3','Seasons'),list)
  }
  if(open.length&&t.tmdb){
   const list=block('seasonlist')
   for(const s of open){const l=el('label'),x=el('input');x.type='checkbox';x.name='season'+s.season;l.append(x,seasonName(s.season),el('small',s.total+' episodes'));list.append(l)}
   nodes.push(el('h3','Ask for seasons'),form([noteField],'Request',(d,f)=>{
    const seasons=open.filter(s=>f.elements['season'+s.season].checked).map(s=>s.season)
    if(!seasons.length)throw Error('Choose at least one season')
    return sent({action:'add',kind:'series',tmdb:t.tmdb,seasons:seasons.join(),note:d.note})
   },...open.length>1?[block('actions',button('Choose all',()=>{for(const x of list.querySelectorAll('input'))x.checked=true}))]:[],list))
  }
 }else if(!t.state&&t.tmdb)nodes.push(form([noteField],'Request',d=>sent({action:'add',kind:'movie',tmdb:t.tmdb,note:d.note})))
 popup(t.title,...nodes)
}
function report(t){
 const parts=t.kind==='series'?t.seasons.flatMap(s=>{const has=s.episodes.filter(e=>e.quality);return has.length?[[s.season+'/',seasonName(s.season)+', all episodes'],...has.map(e=>[s.season+'/'+e.episode,seasonName(s.season)+', episode '+e.episode+(e.title?' · '+e.title:'')])]:[]}):null
 popup('Problem with '+t.title,form([...parts?[['part','Where',parts]]:[],['problem','What is wrong',problems],noteField],'Send',d=>{
  const [season='',episode='']=(d.part||'').split('/')
  return sent({action:'fix',kind:t.kind,id:t.id,problem:d.problem,note:d.note,season,episode})
 }))
}
function better(t){
 popup('Better quality for '+t.title,form([['profile','Quality',[['','Let the administrator choose'],...me.profiles.map(p=>[p.id,p.name])]],noteField],'Send',d=>sent({action:'upgrade',kind:t.kind,id:t.id,...d})))
}
function password(){
 popup('Change password',form([['current','Current password','password',true],['password','New password (at least 15 characters)','password',true],['again','Repeat the new password','password',true]],'Change password',async d=>{
  if(d.password!==d.again)throw Error('Passwords must match')
  const v=await ask('password',{current:d.current,password:d.password});$('modal').close();note(v.message)
 }))
}
function go(name,query=''){history.pushState(null,'','#'+encodeURIComponent(name)+(query?'?q='+encodeURIComponent(query):''));route()}
function route(){
 let [name,p]=location.hash.slice(1).split('?')
 try{name=decodeURIComponent(name)}catch{name=''}
 q=new URLSearchParams(p).get('q')||''
 page=views[name]&&(name!=='Search'||q)?name:'Discover'
 $('term').value=page==='Search'?q:'';$('modal').close();run(render)
}
async function render(){
 if(!me)return
 seq++;note();document.title=page+' • Slayarr'
 $('nav').replaceChildren(...pages.map(name=>{const a=el('a',name,name===page?'current':'');a.href='#'+encodeURIComponent(name);if(name===page)a.setAttribute('aria-current','page');return a}))
 for(const id of ['panel','results','paging'])$(id).replaceChildren()
 await views[page]()
}
async function start(){
 me=await ask('me')
 const out=el('a','Sign out');out.href=BASE+'/logout'
 const full=el('a','Full interface');full.href=BASE+'/'
 $('account').replaceChildren(...me.admin?[full]:[me.password?button(me.name,password):el('span',me.name)],out)
 if(!me.admin&&me.password)$('account').firstChild.title='Change password'
 route()
}
$('global').onsubmit=e=>{e.preventDefault();const text=$('term').value.trim();if(text)go('Search',text)}
$('close').onclick=()=>$('modal').close()
window.addEventListener('pageshow',e=>{if(e.persisted)location.reload()})
window.onpopstate=route
const dark=matchMedia('(prefers-color-scheme: dark)'),shade=()=>document.body.classList.toggle('dark',dark.matches)
dark.addEventListener('change',shade);shade()
// Requests move on without this page. It looks now and then, unless somebody is in the middle of something.
setInterval(()=>{if(me&&page==='My Requests'&&!document.hidden&&!$('modal').open)run(render)},60000)
run(start)
