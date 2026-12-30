// Settings → Custom Formats: the formats with their conditions, their JSON for Radarr and Sonarr, and what Slayarr
// reads from the name of a release.
const formatChips=specs=>specs.map(s=>{const b=raw(badge(s.name,s.negate?'bad':s.required?'good':''));b.title=[s.implementationName,s.negate&&'Negated',s.required&&'Required'].filter(Boolean).join(', ');return b})
// Conditions that many formats begin with.
const usualTitles=[['x264','[xh][ .]?264'],['x265','[xh][ .]?265|hevc'],['Subtitles in the picture','\\b(hc|subbed|\\w*subs?)\\b'],['Surround sound','atmos|true-?hd|dts[ .-]?(hd|es|x)\\b|(ddp?|e-?ac-?3)[ .]?[5-9]']]
const appChoice=[['radarr','Radarr'],['sonarr','Sonarr']]
// `brought` says that the conditions come from an import and are not saved yet.
async function formatEditor(r={},all=[],brought=false){
 const schema=await api('format-schema'),specs=(r.specifications||[]).map(s=>structuredClone(s)),title=schema.find(s=>s.implementation==='ReleaseTitleSpecification')
 const ready=[...usualTitles.map(([name,value])=>({...title,name,fields:title.fields.map(f=>({...f,value}))})),...all.filter(f=>f.id!==r.id).flatMap(f=>(f.specifications||[]).map(s=>({...s,name:f.title+': '+s.name})))]
 const [list,add]=conditionFields(schema,specs,[],ready),held=el('input')
 const f=form([['title','Name',r.title,'text',true],['naming','Include Custom Format when Renaming',Number(r.naming||0),addYes,false,{help:'Then {Custom Formats} in the format of file names has it'}],['score','Default Score',r.score||0,'number',true,{help:'Counts in quality profiles that give this format no score of their own'}],['tag','Tags',r.tag,'text',false,{help:'Separated by commas. With tags, the format only counts for titles with one of them.'}],'Conditions'],'Save',({conditions,...d})=>change('format-conditions',{...d,...(r.id?{id:r.id}:{}),body:JSON.stringify(specs)}))
 // Tells whether a condition changed, for the question before the window closes.
 held.type='hidden';held.name='conditions';Object.defineProperty(held,'value',{get:()=>JSON.stringify(specs)})
 const end=f.lastElementChild
 for(const n of [el('p','The format applies when every type of condition here is met. Of several conditions of one type, one is enough, unless a condition is required.'),held,list,add])f.insertBefore(n,end)
 end.prepend(button('Import',()=>importFormat(all,r)))
 popup((r.id?'Edit':'Add')+' Custom Format',asking(f));if(brought)f.kept.conditions=''
}
// Formats from before there were conditions keep their one expression until somebody clones or replaces it.
function oldFormat(r){
 popup('Edit Custom Format',el('p','This older format uses one case-insensitive expression against the release name. Without tags it applies to all titles.'),asking(form([['title','Name',r.title,'text',true],['tag','Tags, separated by commas',r.tag],['expression','Expression',r.expression,'text',true],['mode','Action',r.mode||'prefer',[['prefer','Score'],['require','Require'],['reject','Reject']]],['score','Score',r.score||0,'number',true]],'Save',d=>change('format',r.id?{...d,id:r.id}:d))))
}
function importFormat(all,into={}){
 popup('Import Custom Format',asking(form([['app','Exported from',lastOf('format','app',appChoice,'radarr'),appChoice,false,{help:'Radarr and Sonarr use different numbers for languages, sources and flags'}],['json','Custom Format JSON','','textarea',true]],'Import',async d=>{
  const got=await api('format-import',{app:d.app,body:d.json});keepLast('format',{app:d.app})
  await formatEditor({...into,...got,expression:''},all,true)
 })))
}
function exportFormat(r){
 const box=el('textarea'),hint=el('p');box.readOnly=true;box.rows=16;box.ariaLabel='Custom Format JSON'
 const load=async()=>{
  const app=f.elements.app.value,{format,foreign}=await api('format-export',{id:r.id,app});box.value=JSON.stringify(format,null,2);keepLast('format',{app})
  hint.textContent=foreign.length?(app==='radarr'?'Radarr':'Sonarr')+' does not know these conditions, so they are left out: '+foreign.join(', '):'';hint.hidden=!foreign.length
 }
 const f=form([['app','For',lastOf('format','app',appChoice,'radarr'),appChoice]],'',()=>{});f.elements.app.addEventListener('change',()=>run(load))
 hint.className='warning';popup('Export Custom Format',f,raw(hint),raw(box),actions(button('Copy',()=>copyText(box.value),'primary'),button('Close',()=>$('modal').close())));return load()
}
// A window to change or remove many entries of a settings page at once. `cells` has what a column shows, and `by` what
// it is sorted by. `acts` are [label, what to do with the ticked rows, whether it is the first choice].
async function manageMany(title,columns,cells,by,load,acts){
 const picks=makePicks(new Set(),x=>x.id),choice={sort:columns[0][0],down:false,arranged:columns.map(c=>[c[0],true])},out=el('div');let rows=await load()
 const buttons=acts.map(([label,fn,main])=>button(label,async()=>{
  const some=rows.filter(picks.has);if(!some.length)throw Error('Select one or more rows first.')
  await fn(some,async text=>{await finished(text);await manageMany(title,columns,cells,by,load,acts)})
 },main?'primary':''))
 const draw=()=>{
  const value=by[choice.sort]||(x=>x[choice.sort]),order=(a,b)=>{const [x,y]=[value(a)??'',value(b)??''];return (typeof x==='string'?x.localeCompare(y):x-y)*(choice.down?-1:1)}
  out.replaceChildren();rows=rows.toSorted(order)
  if(rows.length)listTable({columns,choice,cells,rows,picks,titled:columns[0][0],target:out,sorted:key=>{sortBy(choice,key);draw()}});else out.append(el('p','There is nothing here yet.'))
 }
 popup(title,out,actions(...buttons,button('Close',()=>$('modal').close())));widen();draw()
}
const bulkChoice=[['','No Change'],[1,'Yes'],[0,'No']]
const manageFormats=()=>manageMany('Manage Custom Formats',[column('title','Name',true),column('naming','Include Custom Format when Renaming',true)],{title:[x=>x.title,true],naming:[x=>x.naming?'Yes':'No']},{title:x=>x.title.toLowerCase(),naming:x=>Number(x.naming)},()=>api('formats'),[
 ['Delete',async(some,done)=>{
  if(!confirm('Delete '+some.length+(some.length===1?' custom format?':' custom formats?')))return
  await callApp('movie','DELETE','customformat/bulk',{body:{ids:some.map(x=>x.id)}});await done(some.length+' deleted')
 }],
 ['Edit',(some,done)=>{over('Edit Custom Formats',el('p',some.length+' selected'),asking(form([['naming','Include Custom Format when Renaming','',bulkChoice]],'Apply Changes',async d=>{
  if(d.naming!=='')await callApp('movie','PUT','customformat/bulk',{body:{ids:some.map(x=>x.id),includeCustomFormatWhenRenaming:d.naming==='1'}})
  await done(d.naming===''?'Nothing changed':some.length+' changed')
 })))},true]])
async function formatsPage(gen){
 const rows=await api('formats');if(gen!==seq)return
 const edit=r=>r.expression?oldFormat(r):formatEditor(r,rows)
 tool('Search','Test Parsing',parseWindow);tool('Edit','Manage Custom Formats',manageFormats)
 $('panel').append(el('h1','Custom Formats'),el('p','A custom format recognises releases by its conditions. Quality profiles give it a score, and the release with the higher score wins.'))
 if(rows.length){
  const cards=el('div','','cards')
  cards.append(...rows.map(r=>block('card',block('cardhead',raw(link(r.title,()=>edit(r))),r.naming?badge('In file names'):''),
   r.expression?raw(el('span',({prefer:'Matches',require:'Requires',reject:'Rejects'})[r.mode]+' '+r.expression)):block('labels',...formatChips(r.specifications||[])),
   r.score||r.tag?raw(el('small',[r.score&&'Default score '+r.score,r.tag&&'Only for '+r.tag].filter(Boolean).join(' • '))):'',
   actions(button('Edit',()=>edit(r)),button('Clone',()=>{const copy={...r,id:undefined,title:r.title+' - Copy'};return r.expression?oldFormat(copy):formatEditor(copy,rows,true)}),button('Export',()=>exportFormat(r)),button('Remove',()=>leave('custom format',r.title,'remove-format',{id:r.id,title:r.title}))))))
  $('results').append(cards)
 }
 $('results').append(actions(button('Add Custom Format',()=>formatEditor({},rows),'primary'),button('Import Custom Format',()=>importFormat(rows))))
}

// What Slayarr reads from the name of a release
function parseWindow(){
 const out=el('div'),yes=v=>v?'Yes':'-',or=v=>v===undefined||v===null||v===''||v===0?'-':v,joined=(all,by=x=>x)=>(all||[]).map(by).join(', ')||'-';let turn=0,timer
 const show=(kind,x)=>{
  const film=kind==='movie',p=x[film?'parsedMovieInfo':'parsedEpisodeInfo'];if(!p)return [el('p','This name could not be read.')]
  const q=p.quality,r=q.revision||{},names=film?p.movieTitles:p.seriesTitleInfo?.allTitles,season=p.seasonNumbers||[],own=film?x.movie:x.series,eps=x.episodes||[]
  const part=(title,rows)=>[el('h3',title),factList(rows)]
  return [
   ...part('Release',[['Release Title',p.releaseTitle],[film?'Movie Title':'Series Title',film?p.movieTitle:p.seriesTitle],['Year',or(film?p.year:p.seriesTitleInfo?.year)],...film?[['Edition',or(p.edition)]]:[],['All Titles',joined(names)],['Release Group',or(p.releaseGroup)],['Release Hash',or(p.releaseHash)],...film?[['TMDB ID',p.tmdbId||''],['IMDb ID',p.imdbId||'']]:[]]),
   ...film?[]:part('Episode Information',[[season.length>1?'Season Numbers':'Season Number',season.length===1&&!season[0]&&p.absoluteEpisodeNumbers?.length?'-':joined(season)],['Episode Numbers',joined(p.episodeNumbers)],['Absolute Episode Numbers',joined(p.absoluteEpisodeNumbers)],['Daily',yes(p.isDaily??p.airDate)],['Air Date',or(p.airDate)],['Special',yes(p.special)],['Full Season',yes(p.fullSeason)],['Multi-Season',yes(p.isMultiSeason)],['Partial Season',yes(p.isPartialSeason)]]),
   ...part('Quality',[['Quality',q.quality.name],['Proper',yes(r.version>1&&!r.isRepack)],['Repack',yes(r.isRepack)],['Version',r.version>1?r.version:'-'],['Real',yes(r.real)]]),
   ...part('Languages',[['Languages',joined(x.languages||p.languages,l=>l.name)]]),
   ...part('Details',[[film?'Matched to Movie':'Matched to Series',own?titleLink({kind:film?'movie':'series',id:own.id},own.title):'-'],...film?[['Original Language',own?.originalLanguage?.name]]:[['Matched to Season',joined([...new Set(eps.map(e=>e.seasonNumber))].map(String))],['Matched to Episodes',joined(eps,e=>e.seasonNumber+'x'+String(e.episodeNumber).padStart(2,'0')+' - '+e.title)]],['Custom Formats',joined(x.customFormats,c=>c.name)],['Custom Format Score',String(x.customFormatScore??0)]])]
 }
 const load=async()=>{
  const mine=++turn,{title,kind}=f.read();keepLast('parse',{kind})
  const nodes=title.trim()?show(kind,await callApp(kind,'GET','parse',{query:{title:title.trim()}})):[el('p','Type the name of a release to see what Slayarr reads from it.')]
  if(mine===turn)out.replaceChildren(...nodes)
 }
 const f=form([['kind','Read as',lastOf('parse','kind',['movie','series'],'movie'),[['movie','Movie'],['series','Series']]],['title','Release Title','']],'',()=>load())
 f.elements.title.placeholder='Sintel.2010.1080p.BluRay-GRP';f.elements.title.autocomplete='off'
 f.elements.title.addEventListener('input',()=>{clearTimeout(timer);timer=setTimeout(()=>run(load),300)});f.elements.kind.addEventListener('change',()=>run(load))
 popup('Test Parsing',f,out,actions(button('Close',()=>$('modal').close())));f.elements.title.focus();return load()
}
