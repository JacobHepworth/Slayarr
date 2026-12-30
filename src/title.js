// The page of a film or series, as in Radarr and Sonarr.
const titlePages=['Movie','Show'],openSeasons=new Map()
let besides={}
function openTitle(i){go(i.kind==='series'?'Show':'Movie',String(i.id))}
// A real link, so that it can be opened in another tab.
function titleLink(i,text=i.title){const a=el('a',text);a.href='#'+(i.kind==='series'?'Show':'Movie')+'?q='+i.id;return a}
// Changes something and stays at the same place of the page.
async function stay(path,d){const y=scrollY;await change(path,d);scrollTo(0,y)}
function raw(node){node.dataset.raw='';return node}
function monitorButton(on,fn,disabled=false){
 const b=button('',fn,'monitor'+(on?' on':''),'Monitor')
 b.title=b.ariaLabel=tr(on?'Monitored':'Unmonitored');b.setAttribute('aria-pressed',String(on));b.disabled=disabled
 return b
}
function backdrop(row){
 const frame=block('backdrop')
 fetch(BASE+'/backdrop/'+row.kind+'/'+row.id,{method:'POST',headers:{'X-Slayarr':'1'},redirect:'error'}).then(async r=>{
  if(!r.ok||!frame.isConnected)return
  const img=el('img'),url=URL.createObjectURL(await r.blob())
  img.alt='';img.onload=()=>URL.revokeObjectURL(url);img.src=url;frame.append(img)
 }).catch(()=>{})
 return frame
}
// The pages about a title at other sites. Its number at each can be copied.
function titleSites(kind,item){
 const ids={TMDB:item.tmdbId,IMDb:item.imdbId,TheTVDB:item.tvdbId,Wikidata:item.wikidataId},all=sitesOf(kind,item)
 return block('sites',...[...all.filter(s=>ids[s[0]]),...all.filter(s=>!ids[s[0]])].map(([name,address])=>{
  const a=raw(el('a',name));a.href=address;a.target='_blank';a.rel='noopener noreferrer'
  return ids[name]?block('siteid',a,iconButton('Queue','Copy '+ids[name],()=>copyText(String(ids[name])))):a
 }))
}
function titleHead({item,row,previous,next},monitor,line,facts){
 const image=type=>item.images?.find(i=>i.coverType===type)?.remoteUrl,head=block('titlehead'),cover=image('poster')
 if(image('fanart'))head.append(backdrop(row))
 const side=(to,glyph)=>{if(!to)return '';const a=titleLink({...to,kind:row.kind},'');a.append(icon(glyph));a.title=a.ariaLabel='Go to '+to.title;return raw(a)}
 const about=block('rowtext',
  block('titlename',monitor,raw(el('h1',item.title+(row.kind==='movie'&&item.year?' ('+item.year+')':''))),block('titlesides',side(previous,'Back'),side(next,'Next'))),
  el('p',line.filter(Boolean).join(' • ')))
 about.append(titleSites(row.kind,item))
 const list=block('facts')
 for(const [name,value,own] of facts)if(value){const v=value instanceof Node?value:el('span',value);if(own)raw(v);list.append(block('fact',el('small',name),v))}
 about.append(list,raw(el('p',plain(item.overview))))
 if(!plain(item.overview))about.lastChild.replaceWith(el('p','No description available.'))
 head.append(block('titlebody',poster({kind:row.kind,poster:cover?'/'+cover.split('/').pop():''}),about))
 $('panel').append(head)
}
function people(name,rows,role){
 if(!rows.length)return
 const grid=raw(block('people')),show=list=>grid.append(...list.map(c=>block('person',el('strong',c.personName),el('small',role(c)||''))))
 show(rows.slice(0,12))
 $('results').append(el('h3',name),grid)
 if(rows.length>12){const more=button('More',()=>{more.remove();show(rows.slice(12))});$('results').append(more)}
}
const share=value=>value?'TMDB '+Math.round(value*10)+'%':''
// The dates of a film, or where they could be added.
function releaseDates(item,tmdb){
 const known=[['In Cinemas',item.inCinemas],['Digital Release',item.digitalRelease],['Physical Release',item.physicalRelease]].filter(d=>d[1]).map(([name,date])=>[name,dateCell(date)])
 if(known.length||!tmdb)return known
 const a=el('a','TMDB has none');a.href='https://www.themoviedb.org/movie/'+tmdb;a.target='_blank';a.rel='noopener noreferrer';return [['Release Dates',a]]
}
function moviePage(d,loading,flags){
 const {item,row}=d,file=item.movieFile,query={movieId:row.id}
 tool('Refresh','Refresh & Scan',async()=>{if(row.tmdb)await api('tmdb-refresh',{kind:'movie',id:row.tmdb});await stay('scan')})
 tool('Search','Search Movie',()=>stay('search-title',{id:row.id}));tool('Person','Interactive Search',()=>searchTitle({...row,title:item.title}))
 tool('Edit','Preview Rename',()=>organize('movie','Organize & Rename',query,item.path,'standardMovieFormat'));$('tools').lastElementChild.disabled=!file
 tool('View','Manage Files',()=>manageFiles('movie','Manage Files - '+item.title,{movieId:row.id}));tool('History','History',()=>fileHistory('movie',query))
 tool('Edit','Edit',()=>editTitle(row));tool('Delete','Delete',()=>removeTitle(row))
 if(!row.tmdb)tool('Add','Link TMDB',()=>linkMovie(row))
 titleHead(d,monitorButton(item.monitored,()=>stay('toggle',{id:row.id})),
  [item.certification,item.runtime?runtime(item.runtime):'',share(item.ratings?.tmdb?.value),tr(releaseStates[item.status]||'')],
  [['Path',item.path,true],['Status',loading?stateCell(loading):fileBadge(item)],['Quality Profile',profileName(row.target),true],['Size',item.sizeOnDisk?size(item.sizeOnDisk):''],
   ['Collection',item.collection?.tmdbId?raw(link(item.collection.title||'TMDB',()=>go('Discover','collection/'+item.collection.tmdbId))):''],...releaseDates(item,row.tmdb),
   ['Original Language',item.originalLanguage?.name],['Studio',item.studio,true],['Genres',item.genres?.join(', '),true],['Tags',row.tag,true]])
 movieFiles(file,flags);extraFiles(d.extras)
 people('Cast',d.credits.filter(c=>c.type==='cast'),c=>c.character)
 people('Crew',d.credits.filter(c=>c.type==='crew'),c=>c.job)
 const names=(item.alternateTitles||[]).map(t=>[t.title,{tmdb:'TMDB',mappings:'Mappings',user:'User',indexer:'Indexer'}[t.sourceType]||t.sourceType])
 if(item.originalTitle&&item.originalTitle!==item.title&&!names.some(n=>n[0]===item.originalTitle))names.push([item.originalTitle,'Original Title'])
 $('results').append(el('h3','Titles'))
 if(names.length)table(['Alternative Title','Type'],names.sort((a,b)=>a[0].localeCompare(b[0])),n=>[raw(el('span',n[0])),n[1]]);else $('results').append(el('p','No alternative titles.'))
}
// A season starts open when something in it aired in the last 30 days or is still to come.
function startsOpen(number,episodes){
 const since=Date.now()-30*864e5
 return number>0&&(episodes.some(e=>Date.parse(e.airDateUtc)>since)||episodes.every(e=>!e.airDateUtc))
}
// The status of a series, in the colours it has in the library.
function seriesState(status){
 const [colour,about]={continuing:['blue','More episodes or another season are expected'],ended:['good','No more episodes or seasons are expected'],upcoming:['warn','Announced, but without an exact air date yet'],deleted:['bad','The series was deleted from TMDB']}[status]||[]
 if(!about)return ''
 const b=badge(releaseStates[status],colour);b.title=about;return b
}
function seriesPage(d,downloads,flags){
 const {item,row,episodes}=d,filed=list=>list.filter(e=>e.hasFile).map(e=>e.id),choice=episodeChoice(),last={}
 const seasons=[...item.seasons].sort((a,b)=>b.seasonNumber-a.seasonNumber).map(s=>({...s,episodes:episodes.filter(e=>e.seasonNumber===s.seasonNumber)}))
 if(!openSeasons.has(row.id))openSeasons.set(row.id,new Set(seasons.filter(s=>startsOpen(s.seasonNumber,s.episodes)).map(s=>s.seasonNumber)))
 const open=openSeasons.get(row.id),off=(what,name)=>{if(what){const b=$('tools').lastElementChild;b.disabled=true;if(name)b.title=name}}
 tool('Refresh','Refresh & Scan',async()=>{if(row.tmdb)await api('tmdb-refresh',{kind:'series',id:row.tmdb});await stay('scan')})
 const watched=episodes.some(e=>e.monitored);tool('Search','Search Monitored',()=>stay('search-series',{title:row.title}));off(!item.monitored||!watched,watched?'The series is not monitored':'No monitored episodes in this series')
 const rename=(title,query)=>organize('series',title,query,item.path,(item.seriesType||'standard')+'EpisodeFormat')
 tool('Edit','Preview Rename',()=>rename('Organize & Rename',{seriesId:item.id}));off(!filed(episodes).length)
 tool('View','Manage Episodes',()=>manageFiles('series','Manage Episodes - '+item.title,{seriesId:item.id}))
 tool('History','History',()=>fileHistory('series',{seriesId:item.id},'History',{episodes,series:item}));off(!episodes.length)
 tool('Monitor','Episode Monitoring',()=>monitorEpisodes([{id:item.id,title:item.title}]));tool('Edit','Edit',()=>editTitle(row));tool('Delete','Delete',()=>removeTitle(row))
 if(!row.tmdb)tool('Add','Link TMDB',()=>linkSeries(row))
 const total=item.statistics||{},years=[item.firstAired?.slice(0,4),item.ended?item.lastAired?.slice(0,4):''].filter(Boolean),coming=list=>list.filter(e=>downloads.has(e.id)&&!e.hasFile).length
 const progress=(files,all,list)=>files+(coming(list)?' + '+coming(list):'')+' / '+all
 titleHead(d,monitorButton(item.monitored,()=>stay('group',{title:row.title,season:'',action:item.monitored?'ignore':'monitor'})),
  [years.join('–')+(years.length&&!item.ended?'–':''),item.certification,item.runtime?runtime(item.runtime):'',share(item.ratings?.value)],
  [['Files',el('span',progress(total.episodeFileCount||0,total.episodeCount||0,episodes)+' episodes')],['Status',seriesState(item.status)],
   ['Path',item.path,true],['Quality Profile',profileName(item.qualityProfileId),true],['Size',total.sizeOnDisk?size(total.sizeOnDisk):''],['Series Type',seriesTypes[item.seriesType]],['Language',item.language?.name],
   ['Original Language',item.originalLanguage?.name],['Original Country',countryName({...item,row})],['Network',item.network,true],['Genres',item.genres?.join(', '),true],['Tags',row.tag,true]])
 const names=otherNames(item.alternateTitles,item.title,item.useSceneNumbering)
 if(names.length)$('panel').querySelector('.titlesides').before(iconButton('Info','Alternate Titles',()=>popup('Alternate Titles',nameList(names)),'state'))
 const folds=[],draw=()=>folds.forEach(([n,show])=>open.has(n)&&show(true)),save=()=>{localStorage.episodes=JSON.stringify(choice);draw()}
 for(const s of seasons){
  const n=s.seasonNumber,count=s.statistics||{},body=block('seasonbody'),name=n?'Season '+n:'Specials',files=filed(s.episodes),query={seriesId:item.id,seasonNumber:n}
  const fold=button('',()=>show(!open.has(n)),'seasonname'),done=count.episodeCount&&count.episodeFileCount>=count.episodeCount
  fold.append(el('strong',name));if(s.title&&s.title!==name)fold.append(raw(el('small',s.title)))
  const show=on=>{
   on?open.add(n):open.delete(n);fold.setAttribute('aria-expanded',String(on));body.replaceChildren();if(!on)return
   const rows=sortEpisodes(s.episodes,choice)
   if(rows.length)listTable({columns:episodeColumns,choice,cells:episodeCells,rows,context:{series:item,downloads,flags,rows,last},titled:'title',target:body,sorted:key=>{sortBy(choice,key);save()}});else body.append(el('p','No episodes in this season'))
  }
  const facts=()=>popup(name,factList([['Total',s.episodes.length],['Monitored',s.episodes.filter(e=>e.monitored).length],['With Files',files.length],['Size on Disk',size(count.sizeOnDisk||0)]]))
  const state=badge('',coming(s.episodes)?'blue':done?'good':count.episodeCount&&s.monitored?'bad':'');state.append(link(progress(count.episodeFileCount||0,count.episodeCount||0,s.episodes),facts));state.title='Season Information'
  const can=(b,on)=>{b.disabled=!on;return b},some=s.episodes.some(e=>e.monitored)
  $('results').append(block('season',block('seasonhead',
   monitorButton(s.monitored,()=>stay('group',{title:row.title,season:n,action:s.monitored?'ignore':'monitor'}),!item.monitored&&!s.monitored),fold,state,count.sizeOnDisk?el('small',size(count.sizeOnDisk)):'',
   actions(can(iconButton('Search',some&&item.monitored?'Search Monitored':'No monitored episodes in this season',()=>stay('search-series',{title:row.title,season:n})),some&&item.monitored),
    can(iconButton('Person','Interactive Search',()=>interactiveSearch('series',query,item.title+', '+name)),s.episodes.length),can(iconButton('Edit','Preview Rename',()=>rename('Organize & Rename - '+name,query)),files.length),
    can(iconButton('View','Manage Episodes',()=>manageFiles('series','Manage Episodes - '+name,query)),files.length),can(iconButton('History','History',()=>fileHistory('series',query,'History - '+name,{episodes,series:item})),s.episodes.length),
    iconButton('More','Monitoring and Quality Profile',()=>seasonPass(row,n)))),body))
  folds.push([n,show]);show(open.has(n))
 }
 if(!seasons.length)return empty('No episodes yet','No numbered episodes available yet. Refresh TMDB when the season is announced.')
 tool('View','Table Options',()=>tableOptions({columns:episodeColumns,choice,save,fixed:episodeFixed}),'push')
 const all=()=>{const on=folds.some(([n])=>!open.has(n));folds.forEach(([,show])=>show(on));label()}
 tool('View','Expand all',all)
 const toggle=$('tools').lastChild,label=()=>{toggle.lastChild.data=toggle.title=tr(folds.some(([n])=>!open.has(n))?'Expand all':'Collapse all')}
 label()
}
async function titlePage(gen){
 const d=await api('title-page',{kind:page==='Show'?'series':'movie',id:q})
 if(gen!==seq)return
 besides={previous:d.previous&&{...d.previous,kind:d.row.kind},next:d.next&&{...d.next,kind:d.row.kind}}
 document.title=d.item.title+' • '+(prefs?.host.instanceName||'Slayarr')
 const tv=d.row.kind==='series',files=tv?d.episodes.map(e=>e.episodeFile):[d.item.movieFile]
 const [queue,flags]=await Promise.all([downloadsOf(tv?d.episodes.map(e=>({kind:'series',id:e.id})):[{kind:'movie',id:d.row.id}]),files.some(f=>f?.indexerFlags)?callApp(d.row.kind,'GET','indexerflag'):[]])
 if(gen!==seq)return
 tv?seriesPage(d,new Map([...queue].map(([key,x])=>[Number(key.split(':')[1]),x])),flags):moviePage(d,queue.get('movie:'+d.row.id),flags)
}
document.addEventListener('keydown',e=>{
 const to={ArrowLeft:besides.previous,ArrowRight:besides.next}[e.key]
 if(to&&titlePages.includes(page)&&!$('modal').open&&!e.altKey&&!e.ctrlKey&&!e.metaKey&&!e.shiftKey&&!e.target.closest?.('input,select,textarea,.scroll'))openTitle(to)
})
