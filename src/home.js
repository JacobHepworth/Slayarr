// Dashboard and unified library
function block(cls,...children){const d=el('div','',cls);d.append(...children);return d}
function meter(value,total){
 const track=block('meter'),fill=el('span')
 fill.style.width=Math.min(100,100*value/Math.max(total,1))+'%'
 track.append(fill);return track
}
function dashboardCard(label,graphic,pageName,records,make,emptyText){
 const section=el('section','','dashcard')
 section.append(block('dashhead',icon(graphic),el('strong',tr(label)),link(tr('View all'),()=>go(pageName))))
 if(records.length)for(const r of records)section.append(make(r))
 else section.append(el('p',emptyText,'quiet'))
 return section
}
function dashRow(title,detail,end,...extra){
 return block('dashrow',block('rowtext',el('div',title),el('small',detail),...extra),end)
}
let dashboardTimer
async function dashboard(gen){
 tool('Refresh','Refresh',render);tool('Add','Add Movie',()=>go('Add Movie'));tool('Add','Add Series',()=>go('Add Series'))
 tool('Import','Scan Media',scan);tool('Activity','Tasks',()=>go('Tasks'),'push');tool('Settings','Settings',()=>go('Settings'))
 const d=await api('dashboard');if(seq!==gen)return
 const main=$('panel')
 main.append(block('homeheading',el('h1',tr('Dashboard')),el('small','Updated '+when(d.asof))))
 const tiles=block('tiles')
 function tile(iconName,label,total,detail,fn,cls){
  const b=button('',fn,'tile '+cls)
  b.append(block('tileicon',icon(iconName)),block('tilecount',el('small',tr(label)),el('strong',Number(total).toLocaleString(prefs.locale)),el('small',detail)))
  tiles.append(b)
 }
 tile('Movies','Movies',d.movies,d.movie_files+' with files',()=>openLibrary('movie'),'gold')
 tile('Series','Series',d.series,d.episode_files+' of '+d.episodes+' episodes',()=>openLibrary('series'),'sky')
 tile('Wanted','Wanted',d.missing+d.cutoff,d.missing+' missing · '+d.cutoff+' upgrades',()=>go('Wanted'),'red')
 tile('Activity','Queue',d.queued,d.waiting+' awaiting import',()=>go('Activity'),'green')
 main.append(tiles)
 const strip=block('healthstrip',badge(d.scheduled?'Schedule enabled':'Schedule off',d.scheduled?'good':''),link(d.active+' active indexers',()=>go('Indexers')),link(d.keys?d.linked+' TMDB titles':'Configure TMDB',()=>go('Metadata Source')),link(d.dispatch?'Auto-send enabled':'Manual dispatch',()=>go('Settings')),el('small',d.last?'Last scheduled run '+when(d.last):'No scheduled runs yet'))
 main.append(strip)
 if(d.setup)main.append(block('banner',el('span','Slayarr isn’t set up completely yet. '),link('Continue setup',()=>go('Setup')),' • ',link('Hide',()=>api('finish-setup').then(render))))
 if(d.legacy)main.append(block('banner',el('span',d.legacy+' existing series need a TMDB link. '),link('Review series',()=>openLibrary('series'))))
 const grid=block('dashboardgrid')
 grid.append(
 dashboardCard('Upcoming releases','Calendar','Calendar',d.next,r=>dashRow(r.title,r.kind==='movie'?'Movie':'Episode',badge(day(r.date),'blue')),'No upcoming dates. Add titles with a release date or link a series to TMDB.'),
 dashboardCard('Download activity','Activity','Activity',d.queue,r=>dashRow(r.title,r.progress===null?'Waiting for submission':[r.client,r.state==='Awaiting import'?r.state:r.status].filter(Boolean).join(' · '),r.progress===null?badge('Queued'):el('strong',r.progress+'%'),meter(r.progress||0,100)),'Queue is empty. Releases from indexer searches and RSS appear here.'),
 dashboardCard('Recent events','Activity','Events',d.activity,r=>dashRow(r.title,when(r.date),''),'Activity will appear after your first scan or library change.'),
 dashboardCard('Indexers','Indexers','Indexers',d.indexers,r=>dashRow(r.title,r.queries+' searches'+(r.ms==null?'':' · '+r.ms+' ms average'),!r.enabled?badge('Disabled'):r.ok===null?badge('Untested'):r.ok?badge('Healthy','good'):badge('Failed','bad')),'No sources configured. Add a Newznab or Torznab endpoint in Indexers.'))
 main.append(grid)
 dashboardTimer=setTimeout(()=>{if(gen===seq&&page==='Dashboard'&&!document.hidden)run(render)},60000)
}
document.addEventListener('visibilitychange',()=>{if(!document.hidden&&page==='Dashboard')run(render)})
function openLibrary(kind=''){go('Library','',kind)}
function pageControls(rows,more){
 if(stack.length)$('paging').append(button('Previous',()=>{after=stack.pop();return render()}))
 $('paging').append(el('small',rows.length+' titles • Page '+(stack.length+1)))
 if(more)$('paging').append(button('Next',()=>{stack.push(after);after=rows.at(-1).key;return render()}))
}
function seasonPass(i,s=''){
 const opts=s===''?[['','All seasons']]:[[s,'Season '+s],['','All seasons']]
 const presets=s===''?[['all','All episodes'],['future','Future episodes'],['missing','Missing episodes'],['existing','Episodes with files'],['pilot','Pilot only'],['firstSeason','First season'],['latestSeason','Latest season'],['recent','Past 90 days and future'],['none','No episodes'],['monitorSpecials','Monitor specials'],['unmonitorSpecials','Unmonitor specials']]:[]
 popup(i.title,form([['season','Scope',s,opts],['action','Action','monitor',[['monitor',s===''?'Monitor the series':'Monitor'],['ignore',s===''?'Unmonitor the series':'Unmonitor'],...presets,...qualities]]],'Apply',d=>change('group',{...d,title:i.title})))
}
function showControls(i){
 return actions(button('Edit',()=>editTitle(i)),button('Episode Monitoring',()=>monitorEpisodes([i])),i.tmdb?button('Refresh TMDB',()=>change('tmdb-refresh',{kind:'series',id:i.tmdb})):button('Link TMDB',()=>linkSeries(i)))
}
// Links a series of the library to one that TMDB found.
function linkResult(i,alias){
 popup(i.title,el('p','TMDB '+i.id+' • '+(day(i.air)||'Date unknown')),el('p',plain(i.summary)),form([['target','Quality profile',1080,qualities],['alias','Local series name',alias,'text',true]],'Link to local series',async v=>{
  note('Loading TMDB metadata…')
  const result=await api('add-result',{...v,id:i.id,title:i.title,kind:'series'})
  $('modal').close();if(page==='Library')await render();else openLibrary('series')
  note(result.message)
 }))
}
function linkMovie(i){
 const results=block('seasonlist')
 const find=form([['title','Movie title',i.title.replace(/ (19|20)[0-9]{2}$/,''),'text',true]],'Find in TMDB',async d=>{
   const rows=await api('lookup',{kind:'movie',title:d.title})
   results.replaceChildren()
   for(const r of rows)results.append(block('dashrow',block('rowtext',el('strong',r.title),el('small',(day(r.air)||'Date unknown')+' • TMDB '+r.id)),button('Select',()=>popup('Link '+i.title,el('h3',r.title),el('p',plain(r.summary)),actions(button('Back',()=>linkMovie(i)),button('Link movie',()=>change('link-movie',{id:r.id,local:i.id}),'primary'))))))
   if(!rows.length)results.append(el('p','No matches found.'))
 })
 popup('Link '+i.title,el('p','The local name, path, tag, monitoring and cutoff will be retained.'),find,results)
}
function linkSeries(i){
 const results=block('seasonlist')
 const find=form([['title','Series name',i.title,'text',true]],'Find in TMDB',async d=>{
  results.replaceChildren(el('p','Searching…'))
  const rows=await api('lookup',{kind:'series',title:d.title})
  results.replaceChildren()
  for(const r of rows)results.append(block('dashrow',block('rowtext',el('strong',r.title),el('small',(day(r.air)||'Unknown premiere')+' • TMDB '+r.id)),button('Select',()=>linkResult(r,i.title))))
  if(!rows.length)results.append(el('p','No matches found.'))
 })
 popup('Link '+i.title,el('p','Match by season and episode number. Existing files, tags, cutoffs and monitoring are retained.'),find,results)
}
async function mergedLibrary(gen){
 const tabs=block('tabs')
 for(const [kind,label] of [['','All'],['movie','Movies'],['series','Series']])tabs.append(button(tr(label),()=>go('Library',q,kind),filter===kind?'selected':''))
 $('panel').append(block('homeheading',el('h1',tr('Library')),tabs))
 if(q)$('panel').append(block('bar',el('span','Titles starting with “'+q+'”'),link('Clear search',()=>openLibrary(filter))))
 await listTitles(gen,filter,{nothing:()=>q?empty('“'+q+'” is not in your library','Look it up to add it.',actions(...filter==='series'?[]:[button('Search for a movie',()=>go('Add Movie',q),'primary')],...filter==='movie'?[]:[button('Search for a series',()=>go('Add Series',q),'primary')])):empty('Your library is empty','Add movies and series from TMDB, scan media, or start with a local title.',actions(button('Add manually',()=>manual()),button('Add season',season)))})
}
