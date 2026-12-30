// Discover and Collections: many films at once, with a bar below them for those that are ticked.
// What this browser remembers under a name.
function stored(name){try{return JSON.parse(localStorage[name])}catch{}}
// Draws the results again. Pictures that were loaded stay, so that nothing flickers.
function keepPictures(draw){
 const had=new Map();for(const img of $('results').querySelectorAll('img[data-poster]'))if(img.src)had.set(img.dataset.poster,img)
 draw()
 for(const img of $('results').querySelectorAll('img[data-poster]')){const old=had.get(img.dataset.poster);if(old){had.delete(img.dataset.poster);posterObserver.unobserve(img);img.replaceWith(old)}}
}
// Starts a task and waits until it has ended. Says whether its page is still in front.
async function untilDone(gen,name){
 const job=await api('call',{kind:'movie',method:'POST',path:'command',body:JSON.stringify({name})})
 for(let state=job;gen===seq&&state&&['queued','started'].includes(state.status);){
  await new Promise(r=>setTimeout(r,1000));if(gen!==seq)return false
  state=(await api('call',{kind:'movie',method:'GET',path:'command'})).find(c=>c.id===job.id)
 }
 return gen===seq
}
// Puts the form `f` below the page. It is on while something in `picks` is ticked, and says how many. `all` is the
// button that ticks everything that `shown` gives, and `extra` are more buttons for the bar.
function pickBar(f,{picks,name,shown,all},...extra){
 const main=f.querySelector('.primary'),count=el('strong','','pickcount')
 main.after(...extra);main.before(count);f.className+=' pickbar'
 $('panel').querySelector('.pickbar')?.remove();$('panel').append(f)
 const mark=()=>{
  const n=picks.ids.size;count.textContent=n+' '+name+(n===1?'':'s')+' selected'
  for(const x of f.elements)x.disabled=!n
  all.title=all.lastChild.textContent=n&&n===shown().length?'Unselect All':'Select All'
 }
 // A button that ends its work is enabled again, so this comes after it as well.
 picks.changed=()=>{mark();setTimeout(mark)}
 picks.changed()
}

// Discover: films that lists name, that TMDB recommends for the library, that are trending or popular.
const discoverFixed=['status','isRecommendation','isTrending','isPopular','sortTitle','actions']
const discoverColumns=[
 column('status','Status',true),column('isRecommendation','Recommendation',true),column('isTrending','Trending',true),column('isPopular','Popular',true),column('sortTitle','Movie title',true),
 column('originalLanguage','Original language'),column('collection','Collection'),column('studio','Studio',true),column('year','Year'),column('inCinemas','In cinemas',true),column('digitalRelease','Digital release'),column('physicalRelease','Physical release'),
 column('runtime','Runtime'),column('genres','Genres',false,false),column('tmdbRating','TMDB rating'),column('popularity','Popularity'),column('certification','Certification'),column('lists','Lists',false,false),actionColumn]
const discoverSorts='status sortTitle studio year inCinemas digitalRelease physicalRelease runtime tmdbRating popularity certification'.split(' ')
const discoverFilters=[['all','All',[]],['popular','Popular',[only('isPopular',true)]],['trending','Trending',[only('isTrending',true)]],['newNotExcluded','New Non-Excluded',[only('isExisting',false),only('isExcluded',false)]]]
const discoverFields=[
 ['status','Release status','exact',()=>pick('announced','inCinemas','released','deleted')],['studio','Studio','array',found(x=>x.studio)],['collection','Collection','array',found(x=>x.collection?.title)],['originalLanguage','Original language','exact',found(x=>x.originalLanguage?.name)],
 ['inCinemas','In cinemas','date'],['physicalRelease','Physical release','date'],['digitalRelease','Digital release','date'],['runtime','Runtime','number'],['genres','Genres','array',found(x=>x.genres)],
 ['tmdbRating','TMDB rating','number'],['tmdbVotes','TMDB votes','number'],['popularity','Popularity','number'],['certification','Certification','exact',found(x=>x.certification)],['lists','Lists','array',data=>data.lists],
 ['isExcluded','On the exclusion list','exact',yesNo],['isExisting','In the library','exact',yesNo],['isRecommendation','Recommended','exact',yesNo],['isTrending','Trending','exact',yesNo],['isPopular','Popular','exact',yesNo]]
const discoverOptions={
 posters:[['size','Poster size','large'],['showTitle','Show title',false],['showTmdbRating','Show TMDB rating',false]],
 overview:[['size','Poster size','medium'],['showYear','Show year',true],['showStudio','Show studio',true],['showGenres','Show genres',true],['showTmdbRating','Show TMDB rating',false],['showCertification','Show certification',true]]
}
const discoverSources=[['recommendations','Include recommendations','includeRecommendations'],['trending','Include trending movies','includeTrending'],['popular','Include popular movies','includePopular']]
const discoverFlags=[['isRecommendation','Recommended'],['isPopular','Popular'],['isTrending','Trending']]
// Only TMDB's answer about one film has these.
const detailColumns=['studio','collection','runtime','certification','digitalRelease','physicalRelease']
// What a person chose for a page with three views, which this browser remembers.
function viewChoice(store,usual,columns,options,fixed){
 const saved=stored(store)
 const of=view=>({...Object.fromEntries(options[view].map(([key,,value])=>[key,value])),...saved?.[view]})
 const choice={...usual,...saved,posters:of('posters'),overview:of('overview'),arranged:arrange(columns,saved?.arranged,fixed)}
 return {choice,keep:()=>{localStorage[store]=JSON.stringify(choice)}}
}
function excludeFilm(x,done){
 popup('Exclude - '+x.title+' ('+x.tmdbId+')',el('p','Import lists will not add '+x.title+' any more.'),actions(button('Close',()=>$('modal').close()),button('Exclude',async()=>{
  await excludeFilms([x]);$('modal').close();await done();note('Excluded '+x.title)
 },'primary')))
}
const excludeFilms=all=>api('call',{kind:'movie',method:'POST',path:'importlistexclusion/bulk',body:JSON.stringify(all.map(x=>({tmdbId:x.tmdbId,movieTitle:x.title,movieYear:x.year||0})))})
// The pages about a film at other sites. Its number at IMDb may have to be read first.
async function filmLinks(x){
 if(!x.known&&!x.imdbId){note('Loading…');await fetchDetails('movie',x);note()}
 popup(titleYear(x.title,x.year),siteLinks('movie',x))
}
let filmReader
async function discoverFilms(gen){
 const {choice,keep}=viewChoice('discover',{view:'overview',sort:'popularity',down:true,filter:'newNotExcluded',recommendations:true,trending:true,popular:true},discoverColumns,discoverOptions,discoverFixed)
 if(choice.sort!=='popularity'&&!discoverColumns.some(c=>c[0]===choice.sort&&c[3]))choice.sort='popularity'
 filmReader?.clear()
 let rows=[],shown=[],rules=[],filters=[],lists=[],own=new Map(),places=new Map(),problem='',turn=0
 const details=new Map(),picks=makePicks(new Set(),x=>x.tmdbId),named=key=>discoverColumns.find(c=>c[0]===key)[1],redrawn=()=>{keep();draw()}
 const reader=filmReader=inView('movie',{known:x=>x.known||!!x.runtime,wait:()=>gen!==seq,done:x=>{details.set(x.tmdbId,{...x});again(x)}})
 const value=(x,key,down)=>key==='status'?(x.isExcluded?4:0)+({announced:1,inCinemas:2,released:3}[x.status]||0):sortValue(x,key,down)

 // One film in each view.
 const listNames=x=>x.lists.map(id=>lists.find(l=>l[0]===id)?.[1]).filter(Boolean)
 const open=x=>addTitle('movie',x,async()=>{await load();fillBar()},{name:'discover-movie'})
 function nameOf(x,text=titleYear(x.title,x.year)){
  const id=own.get(x.tmdbId),a=raw(id?titleLink({kind:'movie',id},text):link(text,()=>open(x)));a.title=titleYear(x.title,x.year);return a
 }
 function tools(x){
  const exclude=iconButton('Ignore',x.isExcluded?'Movie already excluded':'Exclude Movie',()=>excludeFilm(x,load));exclude.disabled=x.isExcluded
  return actions(iconButton('Link','Links',()=>filmLinks(x)),exclude)
 }
 function pickBox(x){
  const box=el('input');let range=false;box.type='checkbox';box.className='pickmark';box.ariaLabel='Select '+x.title;box.checked=picks.has(x)
  box.onclick=e=>{range=e.shiftKey};box.onchange=()=>{picks.toggle(shown,x,box.checked,range);for(const [b,other] of boxes)b.checked=picks.has(other);picks.changed()}
  boxes.push([box,x]);return box
 }
 let boxes=[]
 const states=x=>[...x.isExisting?[badge('Already in your library','good')]:[],...x.isExcluded?[badge('Excluded from import lists','bad')]:[]]
 function fact(x,key){
  if(key==='status')return el('span',releaseStates[x.status]||'')
  if(key==='genres')return x.genres?.length?raw(el('span',x.genres.slice(0,2).join(', '))):undefined
  return detail(x,key)
 }
 function posterFor(x){
  const mine=choice.posters,to=nameOf(x,''),art=posterOf('movie',x),bottom=tools(x),lines=[...mine.showTitle?['title']:[],...mine.showTmdbRating?['tmdbRating']:[]]
  if(!lines.includes(choice.sort)&&!['sortTitle','year'].includes(choice.sort))lines.push(choice.sort)
  art.prepend(raw(el('strong',x.title,'postertitle')));to.ariaLabel=to.title;to.append(art);bottom.className+=' postertools'
  const mark=x.isExcluded?el('span','Excluded','postermark deleted'):x.isExisting?el('span','In library','postermark ended'):''
  return block('covercard',block('posterframe',to,pickBox(x),mark,bottom),...lines.map(key=>fact(x,key)).filter(Boolean))
 }
 function overviewFor(x){
  const mine=choice.overview,keys=[['year','showYear'],['studio','showStudio'],['genres','showGenres'],['tmdbRating','showTmdbRating'],['certification','showCertification']].filter(([key,option])=>mine[option]||choice.sort===key).map(k=>k[0])
  const name=nameOf(x),about=nameOf(x,plain(x.overview)),labels=[...discoverFlags.filter(([key])=>x[key]).map(([,text])=>badge(text,'blue')),...listNames(x).map(n=>raw(badge(n)))],art=nameOf(x,'')
  name.className='overviewname';about.className='synopsis';art.ariaLabel=art.title;art.append(posterOf('movie',x))
  const card=block('overviewrow',block('overviewposter',block('posterframe',art,pickBox(x))),block('overviewtext',block('overviewhead',name,tools(x)),block('labels',...states(x),...labels),about,block('overviewfacts',...keys.map(key=>fact(x,key)).filter(Boolean)),siteLinks('movie',x)))
  card.onclick=e=>{if(!e.target.closest('a,button,input')&&!getSelection()?.toString())name.click()}
  return card
 }
 const yes=(key,text)=>[x=>x[key]?badge(text,'blue'):'']
 const lines={...cells,status:[x=>releaseStates[x.status]||''],...Object.fromEntries(discoverFlags.map(([key,text])=>[key,yes(key,text)])),
  sortTitle:[x=>block('rowtext',nameOf(x),...states(x))],lists:[x=>few(listNames(x))],actions:[tools]}
 // A film whose details arrived takes the place of what stood for it.
 function again(x){
  const old=places.get(x);if(!old?.isConnected)return
  if(choice.view==='table'){
   choice.arranged.filter(c=>c[1]).forEach(([key],n)=>{if(!detailColumns.includes(key)&&key!=='genres')return;const [show,isName]=lines[key],v=show(x,choice);old.cells[n+1].replaceChildren(isName?raw(v instanceof Node?v:el('span',v||'')):v??'')});return
  }
  boxes=boxes.filter(b=>b[1]!==x)
  const fresh=choice.view==='posters'?posterFor(x):overviewFor(x),image=old.querySelector('img'),place=fresh.querySelector('img')
  if(image?.src&&place){posterObserver.unobserve(place);place.replaceWith(image)}
  old.replaceWith(fresh);places.set(x,fresh)
 }
 // Whether the view shows something that has to be read for each film.
 const reads=()=>choice.view==='table'?choice.arranged.some(c=>c[1]&&detailColumns.includes(c[0])):choice.view==='overview'?choice.overview.showStudio||choice.overview.showCertification:detailColumns.includes(choice.sort)
 function draw(){
  posterObserver.disconnect();reader.clear();places=new Map();boxes=[];$('results').replaceChildren();$('paging').replaceChildren()
  filterTool.classList.toggle('on',choice.filter!=='newNotExcluded')
  shown=sortTitles(filterTitles(rows,(rules.find(r=>r.key===choice.filter)||rules[0])?.terms||[]),choice.sort,choice.down,value)
  for(const id of [...picks.ids])if(!shown.some(x=>x.tmdbId===id))picks.ids.delete(id)
  picks.changed()
  if(problem)return empty('The movies could not be loaded',problem,actions(button('Try again',load,'primary'),button('Settings',()=>go('Metadata Source'))))
  if(!rows.length)return empty('Nothing to discover yet','Recommendations follow from the movies in your library, and import lists bring more.',actions(button('Import Existing Movies',()=>go('Library Import','','movie'),'primary'),button('Add New Movie',()=>go('Add Movie'),'primary'),button('Add Import List',()=>go('Import Lists'),'primary')))
  if(!shown.length)return empty('All movies are hidden by the filter','Choose another filter to see them.',button('Show all',()=>{choice.filter='all';redrawn()},'primary'))
  // Details are read only for films that come near the window.
  const put=(x,node)=>{places.set(x,node);if(reads())reader.see(node,x)};let list
  if(choice.view==='table')list=listTable({columns:discoverColumns,choice,cells:lines,rows:shown,picks,sorted,long:'page',filled:put})
  else{
   const posters=choice.view==='posters',into=block(posters?'posters shelf':'overviews found '+choice.overview.size)
   $('results').append(into)
   list=longList(into,shown.length,{view:choice.view,blank:()=>block(posters?'covercard waiting':'overviewrow waiting'),fill(n){const x=shown[n],card=posters?posterFor(x):overviewFor(x);put(x,card);return card}})
   if(posters){acrossOf.set(into,choice.posters.size);posterWidths.disconnect();posterWidths.observe(into)}
  }
  $('paging').append(letterBar(shown,list,choice))
 }
 const sorted=key=>{sortBy(choice,key);after='';redrawn()}

 // What to read, and again after a change. The films that are ticked stay ticked.
 async function load(){
  const mine=++turn,ask=path=>api('call',{kind:'movie',method:'GET',path})
  const [films,known,all,titles]=await Promise.all([
   api('call',{kind:'movie',method:'GET',path:'importlist/movie',query:discoverSources.map(([key,,param])=>param+'='+!!choice[key]).join('&')}).then(v=>{problem='';return v},e=>{problem=e.message;return []}),
   api('list-options',{list:'discover'}),ask('importlist'),api('library-titles')])
  if(gen!==seq||mine!==turn)return
  rows=films;lists=all.map(l=>[l.id,l.name]);own=new Map(titles.filter(t=>t.kind==='movie'&&t.tmdb).map(t=>[t.tmdb,t.id]));filters=known.filters
  for(const x of rows){const more=details.get(x.tmdbId);if(more)for(const k in more)if(!(k in x)||['genres','runtime'].includes(k)&&!x.isExisting)x[k]=more[k]}
  rules=[...discoverFilters.map(([key,name,terms])=>({key,name,terms})),...filters.map(f=>({key:'own-'+f.id,name:f.label,terms:f.filters,own:true}))]
  if(!rules.some(r=>r.key===choice.filter))choice.filter='newNotExcluded'
  keepPictures(draw)
 }

 // The bar that adds or excludes everything that is ticked.
 const chosen=()=>rows.filter(picks.has)
 async function addMany(d){
  const all=chosen().filter(x=>!x.isExisting),of=all.length;let done=0
  if(!of)throw Error('These movies are in the library already')
  try{
   while(done<of){
    // Each film is one request to TMDB, so a few go at a time.
    const part=all.slice(done,done+20);note('Adding '+(done+part.length)+' of '+of+'…')
    await api('call',{kind:'movie',method:'POST',path:'importlist/movie',body:JSON.stringify(part.map(x=>({tmdbId:x.tmdbId,title:x.title,qualityProfileId:Number(d.target),rootFolderPath:d.root,monitored:d.monitor!=='none',minimumAvailability:d.minimum,addOptions:{monitor:d.monitor,searchForMovie:d.search==='1'}})))})
    done+=part.length
   }
  }finally{if(done)picks.ids.clear();if(gen===seq)await load()}
  note('Added '+(of===1?all[0].title:of+' movies'))
 }
 const roots=await rootChoices('movie');if(gen!==seq)return
 function fillBar(){
  const keys=['monitor','target','minimum','root','search'],f=lastingForm('discover-movie',keys,[
   ['monitor','Monitor','movieOnly',[['movieOnly','Movie Only'],['movieAndCollection','Movie and Collection'],['none','None']]],['target','Quality Profile',1080,qualities],availability,
   ['root','Root Folder',roots[0]?.[0],roots],['search','Search on Add',1,addYes]],'Add Movies',addMany)
  newRoot(f.elements.root,'movie')
  pickBar(f,{picks,name:'movie',shown:()=>shown,all:selectTool},button('Add Exclusion',async()=>{
   const all=chosen().filter(x=>!x.isExcluded);if(all.length)await excludeFilms(all)
   picks.ids.clear();await load();note(all.length===1?'Excluded '+all[0].title:'Excluded '+all.length+' movies')
  }))
 }
 discoverHeading('')
 tool('Refresh','Refresh Lists',async()=>{
  // The button stays off until the lists were read.
  note('Reading the import lists…');if(await untilDone(gen,'ImportListSync')){await load();note('Import lists refreshed')}
 })
 tool('Check','Select All',()=>{picks.all(shown,picks.ids.size!==shown.length);draw()})
 const selectTool=$('tools').lastElementChild
 function sourceSwitches(){
  return discoverSources.map(([key,text])=>{const box=el('input'),label=el('label','','columnname');box.type='checkbox';box.checked=choice[key];box.onchange=()=>run(()=>{choice[key]=box.checked;keep();return load()});label.append(box,el('span',text));return block('dashrow',label)})
 }
 toolMenu('View','Options',()=>{choice.view==='table'?tableOptions({columns:discoverColumns,choice,fixed:discoverFixed,save:redrawn},...sourceSwitches()):pictureOptions(discoverOptions[choice.view],choice,redrawn,...sourceSwitches())})
 toolMenu('Library','View',()=>[['table','Table'],['posters','Posters'],['overview','Overview']].map(([key,name])=>menuItem(name,choice.view===key&&'✓',()=>{choice.view=key;after='';redrawn()})))
 toolMenu('Sort','Sort',()=>discoverSorts.map(key=>menuItem(key==='sortTitle'?'Title':named(key),choice.sort===key&&(choice.down?'↓':'↑'),()=>sorted(key))))
 const mine={fields:discoverFields,get rows(){return filters},choice,data:async()=>({rows,lists}),save:f=>api('save-library-filter',{kind:'discover',...f}),remove:id=>api('delete-library-filter',{kind:'discover',id}),keep,again:load}
 const filterTool=toolMenu('Filter','Filter',()=>filterItems(rules,choice,key=>{choice.filter=key;after='';redrawn()},mine))
 fillBar()
 note('Loading…');await load();if(gen!==seq)return
 note();redraw=load
}
// Films to discover, and what TMDB calls popular, page by page.
function discoverHeading(mode,...more){
 const tabs=block('tabs');for(const [to,label] of [['','Movies'],['movie','Popular Movies'],['tv','Popular Series']])tabs.append(button(label,()=>go('Discover',to),mode===to?'selected':''))
 $('panel').append(block('homeheading',el('h1','Discover'),tabs,...more))
}

// Collections: each with all its films, which of them the library lacks, and what happens to those.
const collectionOptions=[['size','Poster size','medium'],['detailedProgressBar','Detailed progress bar',true],['showDetails','Show collection status',true],['showOverview','Show overview',true],['showPosters','Show posters',true]]
const collectionFilters=[['all','All',[]],['missing','Missing',[{key:'missingMovies',value:0,type:'greaterThan'}]],['complete','Complete',[only('missingMovies',0)]]]
const collectionFields=[
 ['title','Title','string'],['monitored','Monitored','exact',yesNo],['qualityProfileId','Quality profile','exact',profiled],['rootFolderPath','Root folder','string'],
 ['genres','Genres','array',found(x=>x.genres)],['totalMovies','Total movies','number']]
async function collectionsPage(gen){
 const saved=stored('collections'),choice={sort:'sortTitle',down:false,filter:'all',...saved,view:'overview',overview:{...Object.fromEntries(collectionOptions.map(([key,,value])=>[key,value])),...saved?.overview}}
 const mine=choice.overview,keep=()=>{localStorage.collections=JSON.stringify(choice)},picks=makePicks(new Set(),x=>x.id),redrawn=()=>{keep();keepPictures(draw)}
 const put=(path,body)=>api('call',{kind:'movie',method:'PUT',path,body:JSON.stringify(body)}),get=path=>api('call',{kind:'movie',method:'GET',path})
 let rows=[],shown=[],rules=[],filters=[],own=new Map(),turn=0
 const roots=await rootChoices('movie');if(gen!==seq)return

 // One film, as a poster or as a name. One that the library lacks starts with what its collection says.
 async function add(c,x){
  const tags=await get('tag')
  await addTitle('movie',{...x},load,{usual:{root:roots.short(c.rootFolderPath),monitor:c.monitored?'movieOnly':'none',minimum:c.minimumAvailability,target:c.qualityProfileId,tags:tagNames(c.tags,tags),search:Number(c.searchOnAdd)}})
 }
 function nameOf(c,x,text=titleYear(x.title,x.year)){
  const film=own.get(x.tmdbId),a=raw(film?titleLink({kind:'movie',id:film.id},text):link(text,()=>add(c,x)));a.title=titleYear(x.title,x.year);return a
 }
 const watch=film=>monitorButton(film.monitored,async()=>{await put('movie/editor',{movieIds:[film.id],monitored:!film.monitored});await load()})
 function posterFor(c,x){
  const film=own.get(x.tmdbId),art=posterOf('movie',x),to=nameOf(c,x,'')
  art.prepend(raw(el('strong',x.title,'postertitle')));to.ariaLabel=to.title;to.append(art)
  return block('covercard',block('posterframe',to,film?watch(film):'',x.isExcluded?el('span','Excluded','postermark deleted'):''),film?posterBar({...film,row:{kind:'movie'}},mine.detailedProgressBar):'')
 }
 function lineFor(c,x){
  const film=own.get(x.tmdbId)
  return block('filmname',film?watch(film):'',nameOf(c,x),film?badge(film.hasFile?'Downloaded':'Missing',fileState(film)[1]):'')
 }

 let boxes=[]
 function drawCollection(c){
  const box=el('input');let range=false;box.type='checkbox';box.ariaLabel='Select '+c.title;box.checked=picks.has(c)
  box.onclick=e=>{range=e.shiftKey};box.onchange=()=>{picks.toggle(shown,c,box.checked,range);for(const [b,other] of boxes)b.checked=picks.has(other);picks.changed()}
  boxes.push([box,c])
  const name=raw(link(c.title,()=>go('Discover','collection/'+c.tmdbId)));name.className='overviewname'
  const films=block(mine.showPosters?'filmstrip '+mine.size:'filmnames',...c.movies.map(x=>mine.showPosters?posterFor(c,x):lineFor(c,x)));films.dataset.collection=c.id
  const step=(glyph,label,way)=>iconButton(glyph,label,()=>films.scrollBy({left:way*films.clientWidth*.8,behavior:'smooth'}))
  return block('collectionrow',box,block('overviewtext',
   block('overviewhead',block('collectionname',monitorButton(c.monitored,async()=>{await put('collection/'+c.id,{monitored:!c.monitored});await load()}),name,iconButton('Edit','Edit Collection',()=>edit(c))),
    mine.showPosters?actions(step('Back','Scroll back',-1),step('Next','Scroll on',1)):''),
   mine.showDetails?block('overviewfacts',el('span',c.missingMovies+(c.missingMovies===1?' movie':' movies')+' missing from your library'),raw(el('span',profileName(c.qualityProfileId))),raw(el('span',c.rootFolderPath)),c.genres.length?few(c.genres):''):'',
   mine.showOverview&&c.overview?raw(el('div',plain(c.overview),'synopsis')):'',films))
 }
 function draw(){
  // A row of posters stays where it was scrolled to.
  const lefts=new Map([...$('results').querySelectorAll('.filmstrip')].map(n=>[n.dataset.collection,n.scrollLeft]))
  posterObserver.disconnect();boxes=[];$('results').replaceChildren();$('paging').replaceChildren();filterTool.classList.toggle('on',choice.filter!=='all')
  shown=sortTitles(filterTitles(rows,(rules.find(r=>r.key===choice.filter)||rules[0]).terms),choice.sort,choice.down)
  for(const id of [...picks.ids])if(!shown.some(c=>c.id===id))picks.ids.delete(id)
  picks.changed?.()
  if(!rows.length)return empty('No collections yet','A collection appears here once a movie of it is in your library.',actions(button('Import Existing Movies',()=>go('Library Import','','movie'),'primary'),button('Add New Movie',()=>go('Add Movie'),'primary')))
  if(!shown.length)return empty('All collections are hidden by the filter','Choose another filter to see them.',button('Show all',()=>{choice.filter='all';redrawn()},'primary'))
  const into=block('collectionlist');$('results').append(into)
  const list=longList(into,shown.length,{view:'collections',blank:()=>block('collectionrow waiting'),fill(n){const row=drawCollection(shown[n]),strip=row.querySelector('.filmstrip');if(strip&&lefts.has(strip.dataset.collection))setTimeout(()=>{strip.scrollLeft=lefts.get(strip.dataset.collection)});return row}})
  $('paging').append(letterBar(shown,list,choice))
 }
 async function load(){
  const turned=++turn,[all,films,known]=await Promise.all([get('collection'),get('movie'),api('list-options',{list:'collections'})])
  if(gen!==seq||turned!==turn)return
  own=new Map(films.map(m=>[m.tmdbId,m]));filters=known.filters
  rows=all.map(c=>{
   const movies=c.movies||[]
   return {...c,missingMovies:c.missingMovies||0,totalMovies:movies.length,genres:[...new Set(movies.flatMap(m=>m.genres||[]))],
    // The newest first, as upstream.
    movies:movies.map(m=>({...m,remotePoster:m.images?.find(i=>i.coverType==='poster')?.remoteUrl})).sort((a,b)=>(b.year||0)-(a.year||0))}
  })
  rules=[...collectionFilters.map(([key,name,terms])=>({key,name,terms})),...filters.map(f=>({key:'own-'+f.id,name:f.label,terms:f.filters,own:true}))]
  if(!rules.some(r=>r.key===choice.filter))choice.filter='all'
  keepPictures(draw)
 }

 async function edit(c){
  const tags=await get('tag'),f=form([['monitored','Monitored',Number(c.monitored),addYes,false,{help:'New movies of this collection are added to the library'}],availabilityOf(c.minimumAvailability),['target','Quality Profile',c.qualityProfileId,qualities],
   ['root','Root Folder',roots.short(c.rootFolderPath),roots],['tags','Tags, separated by commas',tagNames(c.tags,tags)],['search','Search on Add',Number(c.searchOnAdd),addYes,false,{help:'Movies of this collection are searched for when they are added'}]],'Save',async d=>{
   await put('collection/'+c.id,{monitored:d.monitored==='1',minimumAvailability:d.minimum,qualityProfileId:Number(d.target),rootFolderPath:d.root,tags:await tagNumbers('movie',d.tags),searchOnAdd:d.search==='1'})
   $('modal').close();await load();note('Saved '+c.title)
  })
  suggestTags(f.elements.tags,tags.map(t=>t.label));newRoot(f.elements.root,'movie')
  const cover=c.images?.find(i=>i.coverType==='poster')?.remoteUrl
  popup('Edit - '+c.title,block('metainfo',posterOf('movie',{remotePoster:cover}),raw(el('p',plain(c.overview),'synopsis'))),asking(f))
 }
 // The bar changes everything that is ticked. What says No Change stays as it is.
 function fillBar(){
  const same=['','No Change'],flags=[same,[1,'Monitored'],[0,'Unmonitored']]
  const f=form([['monitored','Monitor Collection','',flags],['members','Monitor Movies','',flags],['target','Quality Profile','',[same,...qualities]],availability.with(2,'').with(3,[same,...availability[3]]),['root','Root Folder','',[same,...roots]],['search','Search Movies on Add','',[same,...addYes]]],'Update Selected',async d=>{
   const body={collectionIds:[...picks.ids]},n=body.collectionIds.length
   if(d.monitored)body.monitored=d.monitored==='1'
   if(d.members)body.monitorMovies=d.members==='1'
   if(d.target)body.qualityProfileId=Number(d.target)
   if(d.minimum)body.minimumAvailability=d.minimum
   if(d.root)body.rootFolderPath=d.root
   if(d.search)body.searchOnAdd=d.search==='1'
   if(Object.keys(body).length===1)return
   await put('collection',body);await load();fillBar();note('Updated '+n+(n===1?' collection':' collections'))
  })
  newRoot(f.elements.root,'movie');pickBar(f,{picks,name:'collection',shown:()=>shown,all:selectTool})
 }
 $('panel').append(block('homeheading',el('h1','Collections')))
 tool('Refresh','Refresh Collections',async()=>{note('Reading the collections…');if(await untilDone(gen,'RefreshCollections')){await load();note('Collections refreshed')}})
 tool('Check','Select All',()=>{picks.all(shown,picks.ids.size!==shown.length);keepPictures(draw)})
 const selectTool=$('tools').lastElementChild,sorted=key=>{sortBy(choice,key);after='';redrawn()}
 toolMenu('View','Options',()=>{pictureOptions(collectionOptions,choice,redrawn)})
 toolMenu('Sort','Sort',()=>[['sortTitle','Title'],['missingMovies','Missing']].map(([key,name])=>menuItem(name,choice.sort===key&&(choice.down?'↓':'↑'),()=>sorted(key))))
 const custom={fields:collectionFields,get rows(){return filters},choice,data:async()=>({rows}),save:f=>api('save-library-filter',{kind:'collections',...f}),remove:id=>api('delete-library-filter',{kind:'collections',id}),keep,again:load}
 const filterTool=toolMenu('Filter','Filter',()=>filterItems(rules,choice,key=>{choice.filter=key;after='';redrawn()},custom))
 note('Loading…');await load();if(gen!==seq)return
 fillBar();note();redraw=load
}
