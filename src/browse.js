// The library: sorting, filters and columns, as in Radarr and Sonarr.
// Library rules
const compares={
 contains:(a,b)=>Array.isArray(a)?a.includes(b):String(a).toLowerCase().includes(String(b).toLowerCase()),
 startsWith:(a,b)=>String(a).toLowerCase().startsWith(String(b).toLowerCase()),
 endsWith:(a,b)=>String(a).toLowerCase().endsWith(String(b).toLowerCase()),
 equal:(a,b)=>a===b,greaterThan:(a,b)=>a>b,greaterThanOrEqual:(a,b)=>a>=b,lessThan:(a,b)=>a<b,lessThanOrEqual:(a,b)=>a<=b
}
for(const type of ['contains','startsWith','endsWith','equal'])compares['not'+type[0].toUpperCase()+type.slice(1)]=(a,b)=>!compares[type](a,b)
const dateFields=['added','inCinemas','digitalRelease','physicalRelease','releaseDate','nextAiring','previousAiring']
function shift(now,amount,unit){
 const at=new Date(now)
 if(unit==='months')at.setMonth(at.getMonth()+amount);else at.setTime(at.getTime()+amount*({seconds:1,minutes:60,hours:3600,days:86400,weeks:604800}[unit]||0)*1000)
 return at.getTime()
}
function dateMatches(value,wanted,type,now){
 const at=Date.parse(value)
 if(Number.isNaN(at))return false
 if(typeof wanted==='string'){const day=Date.parse(wanted+(wanted.length===10?'T00:00:00':''));return type==='lessThan'?at<day:type==='greaterThan'&&at>day}
 const n=Number(wanted?.value)
 return {inLast:()=>at>shift(now,-n,wanted.time)&&at<now,notInLast:()=>at<shift(now,-n,wanted.time),inNext:()=>at>now&&at<shift(now,n,wanted.time),notInNext:()=>at>shift(now,n,wanted.time)}[type]?.()??false
}
const share100=s=>s.episodeCount?s.episodeFileCount/s.episodeCount*100:100
function monitoredPart(on,all){return on===0?'none':on===all?'all':'partial'}
// What a filter compares. A property that a title lacks matches nothing.
function filterValue(x,key){
 const s=x.statistics||{},seasons=x.seasons||[],r=x.ratings||{},rated=(name,part)=>r[name]?.[part]??0
 const known={
  kind:()=>x.row?.kind,namingConvention:()=>!!x.row?.namingConvention,
  collection:()=>x.collection?.title||'',originalLanguage:()=>x.originalLanguage?.name||'',releaseGroups:()=>s.releaseGroups||[],releaseTypes:()=>s.releaseTypes||[],
  movieFileQualities:()=>(s.movieFileQualities||[]).map(q=>q.id),episodeFileQualities:()=>(s.episodeFileQualities||[]).map(q=>q.id),sizeOnDisk:()=>s.sizeOnDisk||0,
  tmdbRating:()=>rated('tmdb','value')*10,tmdbVotes:()=>rated('tmdb','votes'),imdbRating:()=>rated('imdb','value'),imdbVotes:()=>rated('imdb','votes'),
  rottenTomatoesRating:()=>rated('rottenTomatoes','value'),traktRating:()=>rated('trakt','value')*10,traktVotes:()=>rated('trakt','votes'),
  qualityCutoffNotMet:()=>x.movieFile?.qualityCutoffNotMet,
  missing:()=>x.statistics&&'episodeCount' in s?s.episodeCount>s.episodeFileCount:x.monitored&&!x.hasFile,
  episodeProgress:()=>share100(s),seasonCount:()=>s.seasonCount||0,averageSizePerEpisode:()=>s.episodeFileCount?(s.sizeOnDisk||0)/s.episodeFileCount:0,
  ratings:()=>(r.value||0)*10,ratingVotes:()=>r.votes||0,
  // A whole season that has aired, without a single file.
  hasMissingSeason:()=>seasons.some(({seasonNumber:n,statistics:t={}})=>n>0&&t.totalEpisodeCount>0&&t.episodeCount===t.totalEpisodeCount&&!t.episodeFileCount),
  seasonsMonitoredStatus:()=>{const all=seasons.filter(n=>n.seasonNumber>0);return monitoredPart(all.filter(n=>n.monitored).length,all.length)},
  episodesMonitoredStatus:()=>{const extra=seasons.find(n=>n.seasonNumber===0)?.statistics||{};return monitoredPart((s.monitoredEpisodeCount||0)-(extra.monitoredEpisodeCount||0),(s.totalEpisodeCount||0)-(extra.totalEpisodeCount||0))}
 }[key]
 return known?known():x[key]
}
// Each term has to match. Of several values one is enough, unless the term excludes them.
function filterTitles(rows,terms,now=Date.now()){
 return rows.filter(x=>terms.every(({key,value,type='equal'})=>{
  const own=filterValue(x,key)
  if(own===undefined||own===null)return false
  const one=v=>dateFields.includes(key)?dateMatches(own,v,type,now):compares[type]?.(own,v)??false
  return Array.isArray(value)?type==='notContains'||type==='notEqual'?value.every(one):value.some(one):one(value)
 }))
}
const only=(key,value)=>({key,value,type:'equal'}),builtIn=[['all','All',[]],['monitored','Monitored only',[only('monitored',true)]]],without=name=>['unmonitored',name,[only('monitored',false)]],oddNames=['naming','Abnormal naming',[only('namingConvention',true)]]
const libraryFilters={
 '':[...builtIn,without('Unmonitored'),['missing','Missing',[only('missing',true)]],oddNames],
 movie:[...builtIn,without('Unmonitored'),['missing','Missing',[only('monitored',true),only('hasFile',false)]],['wanted','Wanted',[only('monitored',true),only('hasFile',false),only('isAvailable',true)]],['cutoffunmet','Cutoff unmet',[only('monitored',true),only('hasFile',true),only('qualityCutoffNotMet',true)]],oddNames],
 series:[...builtIn,without('Unmonitored only'),['continuing','Continuing only',[only('status','continuing')]],['ended','Ended only',[only('status','ended')]],['missing','Missing episodes',[only('missing',true)]],oddNames]
}
function seasonOrder(x){return x.seasonTypes?.find(t=>t.type===x.seasonType)?.name??x.seasonType}
function sortValue(x,key,down){
 const s=x.statistics||{},r=x.ratings||{},film='hasFile' in x,far=down?-Infinity:Infinity
 if(dateFields.includes(key)&&key!=='added')return x[key]?Date.parse(x[key]):far
 const known={
  kind:()=>film?0:1,
  status:()=>film?(x.monitored?4:0)+({announced:1,inCinemas:2,released:3}[x.status]||0):(x.monitored?2:0)+(x.status==='continuing'?1:0),
  movieStatus:()=>String((x.isAvailable?1:0)+(x.monitored?2:0)+(x.movieFile?x.movieFile.qualityCutoffNotMet?4:8:0)).padStart(2,'0')+(x.movieFile?.quality?.quality.name||''),
  progress:()=>film?x.hasFile?100:0:share100(s),episodeProgress:()=>share100(s)+(s.episodeCount||0)/1e6,episodeCount:()=>s.totalEpisodeCount||0,seasonCount:()=>s.seasonCount||0,
  studio:()=>(x.studio||'').toLowerCase(),network:()=>(x.network||'').toLowerCase(),collection:()=>x.collection?.title,originalLanguage:()=>x.originalLanguage?.name||'',language:()=>x.language?.name||'',
  latestSeason:()=>Math.max(0,...(x.seasons||[]).map(n=>n.seasonNumber)),year:()=>x.year||undefined,sizeOnDisk:()=>s.sizeOnDisk||0,averageSizePerEpisode:()=>s.episodeFileCount?(s.sizeOnDisk||0)/s.episodeFileCount:0,
  fileType:()=>x.row.fileType,namingConvention:()=>x.row.namingConvention?1:0,seasonType:()=>seasonOrder(x),ratings:()=>r.value||0,tmdbRating:()=>r.tmdb?.value||0,rating:()=>r.tmdb?.value??r.value??0,monitorNewItems:()=>x.monitorNewItems==='all'?1:0,
  releaseGroups:()=>s.releaseGroups?.length?s.releaseGroups.map(g=>g.toLowerCase()).sort().join():undefined,
  movieFileQualities:()=>(s.movieFileQualities||[]).map(q=>q.name).join(),episodeFileQualities:()=>(s.episodeFileQualities||[]).map(q=>q.name).join(),releaseTypes:()=>(s.releaseTypes||[]).join()
 }[key]
 const value=known?known():x[key]
 return Array.isArray(value)?value.join():value??undefined
}
// Titles that are equal stay in the order of their names.
function sortTitles(rows,key,down=false,value=sortValue){
 const order=(a,b)=>a===b?0:a===undefined?1:b===undefined?-1:a<b?-1:a>b?1:0
 return rows.map(x=>[value(x,key,down),sortValue(x,'sortTitle'),x]).sort((a,b)=>(down?-1:1)*order(a[0],b[0])||order(a[1],b[1])).map(x=>x[2])
}
// Sorting by the same again turns the order around. Another one keeps the direction.
function sortBy(choice,key){
 if(choice.sort===key)choice.down=!choice.down
 choice.sort=key
}
// These columns always show, and stay at their place.
const fixedColumns=['status','sortTitle','actions']
// The columns as they were arranged, with those that are new to this browser at their usual place.
function arrange(usual,saved,fixed=fixedColumns){
 const all=(saved||[]).filter(([key])=>usual.some(c=>c[0]===key)).map(([key,on])=>[key,!!on]),free=usual.findIndex(c=>!fixed.includes(c[0]))
 usual.forEach((c,n)=>{if(!all.some(k=>k[0]===c[0]))all.splice(n,0,[c[0],!!c[2]])})
 const kept=columns=>columns.filter(c=>fixed.includes(c[0])).map(c=>[c[0],true])
 return [...kept(usual.slice(0,free)),...all.filter(c=>!fixed.includes(c[0])),...kept(usual.slice(free))]
}
const releaseStates={announced:'Announced',inCinemas:'In cinemas',released:'Released',continuing:'Continuing',ended:'Ended',upcoming:'Upcoming',deleted:'Deleted'}
const seriesTypes={standard:'Standard',daily:'Daily',anime:'Anime'},releaseTypeNames={unknown:'Unknown',singleEpisode:'Single episode',multiEpisode:'Multiple episodes',seasonPack:'Season pack'}
// Each column: its key and name, whether it shows at first, and whether its heading sorts.
const column=(key,name,shown=false,sorts=true)=>[key,name,shown,sorts],actionColumn=column('actions','Actions',true,false)
const libraryColumns={
 '':[
  column('status','Status',true),column('sortTitle','Title',true),column('kind','Type',true),column('progress','Library status',true),column('qualityProfileId','Quality profile',true),column('originalLanguage','Original language'),
  column('added','Added'),column('year','Year'),column('path','Path'),column('fileType','File type'),column('namingConvention','Naming convention',true),column('sizeOnDisk','Size on disk'),column('genres','Genres',false,false),column('rating','Rating'),column('certification','Certification'),column('tags','Tags'),actionColumn],
 movie:[
  column('status','Release status',true),column('sortTitle','Movie title',true),column('originalTitle','Original title'),column('collection','Collection'),column('studio','Studio',true),column('qualityProfileId','Quality profile',true),
  column('originalLanguage','Original language'),column('added','Added'),column('year','Year'),column('inCinemas','In cinemas'),column('digitalRelease','Digital release'),column('physicalRelease','Physical release'),column('releaseDate','Release date'),
  column('runtime','Runtime'),column('minimumAvailability','Minimum availability'),column('path','Path'),column('fileType','File type'),column('namingConvention','Naming convention',true),column('sizeOnDisk','Size on disk'),column('genres','Genres',false,false),column('keywords','Keywords',false,false),column('movieStatus','Status',true),
  column('tmdbRating','TMDB rating'),column('popularity','Popularity'),column('certification','Certification'),column('releaseGroups','Release group'),column('movieFileQualities','Movie file qualities',false,false),column('tags','Tags'),actionColumn],
 series:[
  column('status','Status',true),column('sortTitle','Series title',true),column('seriesType','Type'),column('network','Network',true),column('qualityProfileId','Quality profile',true),column('nextAiring','Next airing',true),column('previousAiring','Previous airing'),
  column('originalCountry','Original country'),column('originalLanguage','Original language'),column('added','Added'),column('seasonCount','Seasons',true),column('seasonFolder','Season folder'),column('episodeProgress','Episodes',true),column('episodeCount','Episode count'),
  column('latestSeason','Latest season'),column('year','Year'),column('path','Path'),column('fileType','File type'),column('namingConvention','Naming convention',true),column('sizeOnDisk','Size on disk'),column('averageSizePerEpisode','Average size'),column('genres','Genres',false,false),column('ratings','Rating'),column('certification','Certification',false,false),
  column('releaseGroups','Release groups',false,false),column('releaseTypes','Release types',false,false),column('episodeFileQualities','Episode file qualities',false,false),column('tags','Tags'),column('useSceneNumbering','Scene numbering'),
  column('monitorNewItems','Monitor new seasons'),column('language','Language'),column('seasonType','Episode order'),actionColumn]
}
// What posters and the overview can show: option, name and what it is at first.
const optionNames={size:'Poster size',detailedProgressBar:'Detailed progress bar',showTitle:'Show title',showMonitored:'Show monitored',showStudio:'Show studio',showNetwork:'Show network',showQualityProfile:'Show quality profile',
 showCinemaRelease:'Show cinema release date',showDigitalRelease:'Show digital release date',showPhysicalRelease:'Show physical release date',showReleaseDate:'Show release date',showTmdbRating:'Show TMDB rating',
 showPreviousAiring:'Show previous airing',showAdded:'Show date added',showSeasonCount:'Show season count',showPath:'Show path',showSizeOnDisk:'Show size on disk',showTags:'Show tags',showSearchAction:'Show search',showStatuses:'Show statuses'}
const optionsOf=(size,shown,order)=>order.split(' ').map(key=>[key,optionNames[key],key==='size'?size:key==='showStatuses'?['deleted']:shown.split(' ').includes(key)])
const viewOptions={
 posters:{
  '':optionsOf('large','detailedProgressBar showMonitored showQualityProfile','size detailedProgressBar showTitle showMonitored showQualityProfile showTags showSearchAction'),
  movie:optionsOf('large','detailedProgressBar showMonitored showQualityProfile','size detailedProgressBar showTitle showMonitored showQualityProfile showCinemaRelease showDigitalRelease showPhysicalRelease showReleaseDate showTmdbRating showTags showSearchAction'),
  series:optionsOf('large','detailedProgressBar showMonitored showQualityProfile','size detailedProgressBar showTitle showMonitored showQualityProfile showTags showSearchAction showStatuses')
 },
 overview:{
  '':optionsOf('medium','detailedProgressBar showMonitored showQualityProfile','size detailedProgressBar showMonitored showQualityProfile showAdded showPath showSizeOnDisk showTags showSearchAction'),
  movie:optionsOf('medium','detailedProgressBar showMonitored showStudio showQualityProfile','size detailedProgressBar showMonitored showStudio showQualityProfile showAdded showPath showSizeOnDisk showTags showSearchAction'),
  series:optionsOf('medium','detailedProgressBar showMonitored showNetwork showQualityProfile showSeasonCount','size detailedProgressBar showMonitored showNetwork showQualityProfile showPreviousAiring showAdded showSeasonCount showPath showSizeOnDisk showTags showSearchAction')
 }
}
const usualOptions=(view,kind)=>Object.fromEntries(viewOptions[view][kind].map(([key,,value])=>[key,value]))
// The details a title can show in each view, in their order, and the option for each. The next airing always shows.
const lineOptions={title:'showTitle',monitored:'showMonitored',studio:'showStudio',network:'showNetwork',qualityProfileId:'showQualityProfile',inCinemas:'showCinemaRelease',digitalRelease:'showDigitalRelease',physicalRelease:'showPhysicalRelease',releaseDate:'showReleaseDate',
 tmdbRating:'showTmdbRating',previousAiring:'showPreviousAiring',added:'showAdded',seasonCount:'showSeasonCount',path:'showPath',sizeOnDisk:'showSizeOnDisk',tags:'showTags'}
const viewLines={
 posters:{
  '':'title monitored qualityProfileId nextAiring tags added year rating path namingConvention sizeOnDisk certification originalLanguage',
  movie:'title monitored qualityProfileId inCinemas digitalRelease physicalRelease releaseDate tmdbRating tags studio added year path namingConvention sizeOnDisk popularity certification originalTitle originalLanguage',
  series:'title monitored qualityProfileId nextAiring tags network originalCountry originalLanguage previousAiring added seasonCount path namingConvention sizeOnDisk ratings'
 },
 overview:{
  '':'nextAiring monitored qualityProfileId added path namingConvention sizeOnDisk tags',
  movie:'monitored studio qualityProfileId added path namingConvention sizeOnDisk tags',
  series:'nextAiring network monitored qualityProfileId previousAiring added seasonCount sizeOnDisk tags path namingConvention'
 }
}
// What the titles are sorted by shows as well, except for tags in the overview.
function linesOf(view,kind,options,sort){
 return viewLines[view][kind].split(' ').filter(key=>key==='nextAiring'||options[lineOptions[key]]||key===sort&&!(view==='overview'&&key==='tags'))
}
// How many posters fit side by side.
function postersAcross(width,size,small=false){
 const most=small?172:182,full=Math.floor(width/most),each=width%most?Math.floor(width/(full+{small:3,medium:2,large:1}[size])):most
 return Math.max(1,Math.floor(width/Math.max(1,each)))
}
// The Sort menu has fewer choices than the headings, and some other names.
const menuNames={status:'Monitored/Status',sortTitle:'Title',averageSizePerEpisode:'Average size per episode'}
const sortsOf=(kind,keys)=>keys.split(' ').map(key=>[key,menuNames[key]||libraryColumns[kind].find(c=>c[0]===key)[1]])
const librarySorts={
 '':sortsOf('','status sortTitle kind progress qualityProfileId added year rating path fileType namingConvention sizeOnDisk certification originalLanguage tags'),
 movie:sortsOf('movie','status sortTitle studio qualityProfileId added year inCinemas digitalRelease physicalRelease releaseDate tmdbRating popularity path fileType namingConvention sizeOnDisk certification originalTitle originalLanguage tags'),
 series:sortsOf('series','status sortTitle network originalCountry originalLanguage qualityProfileId nextAiring previousAiring added seasonCount episodeProgress episodeCount latestSeason path fileType namingConvention sizeOnDisk averageSizePerEpisode tags ratings')
}
// What custom filters can ask for. Those with choices take several values at once.
const exact=[['equal','is'],['notEqual','is not']],inList=[['contains','contains'],['notContains','does not contain']]
const operators={
 exact,only:[['equal','is']],array:inList,
 string:[...inList,['equal','equal'],['notEqual','not equal'],['startsWith','starts with'],['notStartsWith','does not start with'],['endsWith','ends with'],['notEndsWith','does not end with']],
 number:[['equal','equal'],['greaterThan','greater than'],['greaterThanOrEqual','greater than or equal'],['lessThan','less than'],['lessThanOrEqual','less than or equal'],['notEqual','not equal']],
 date:[['lessThan','before'],['greaterThan','after'],['inLast','in the last'],['notInLast','not in the last'],['inNext','in the next'],['notInNext','not in the next']]
}
const dateUnits=['seconds','minutes','hours','days','weeks','months']
const pairs=map=>Object.entries(map),pick=(...keys)=>keys.map(k=>[k,releaseStates[k]])
const yesNo=()=>[[true,'Yes'],[false,'No']],portions=()=>[['all','All'],['partial','Partial'],['none','None']]
const found=(of,name)=>data=>[...new Set(data.rows.flatMap(x=>of(x)).filter(Boolean))].sort((a,b)=>a.localeCompare(b)).map(v=>[v,v]),fileQualities=key=>data=>[...new Map(data.rows.flatMap(x=>x.statistics?.[key]||[]).map(v=>[v.id,v.name]))]
const tagged=data=>data.tags.map(t=>[t.id,t.label]),profiled=()=>qualities
const common={
 before:[['monitored','Monitored','exact',yesNo]],
 after:[['qualityProfileId','Quality profile','exact',profiled],['added','Added','date'],['year','Year','number'],['path','Path','string'],['namingConvention','Naming convention','exact',()=>[[false,'Standard'],[true,'Abnormal']]],['sizeOnDisk','Size on disk','number','bytes'],['genres','Genres','array',found(x=>x.genres)],['originalLanguage','Original language','exact',found(x=>x.originalLanguage?.name)],['releaseGroups','Release groups','array',found(x=>x.statistics?.releaseGroups)],['certification','Certification','exact',found(x=>x.certification)],['tags','Tags','array',tagged]]
}
const filterFields={
 '':[...common.before,['kind','Type','exact',()=>[['movie','Movie'],['series','Series']]],['title','Title','string'],['status','Status','exact',()=>pick('announced','inCinemas','released','continuing','upcoming','ended','deleted')],...common.after],
 movie:[...common.before,['isAvailable','Considered available','exact',yesNo],['minimumAvailability','Minimum availability','exact',()=>pick('announced','inCinemas','released')],['title','Title','string'],['originalTitle','Original title','string'],['movieFileQualities','Movie file qualities','array',fileQualities('movieFileQualities')],['status','Release status','exact',()=>pick('announced','inCinemas','released','deleted')],['studio','Studio','exact',found(x=>x.studio)],['collection','Collection','array',found(x=>x.collection?.title)],...common.after,
  ['inCinemas','In cinemas','date'],['digitalRelease','Digital release','date'],['physicalRelease','Physical release','date'],['releaseDate','Release date','date'],['runtime','Runtime','number'],['keywords','Keywords','array',found(x=>x.keywords)],['tmdbRating','TMDB rating','number'],['tmdbVotes','TMDB votes','number'],['popularity','Popularity','number']],
 series:[...common.before,['status','Status','exact',()=>pick('continuing','upcoming','ended','deleted')],['seriesType','Type','exact',()=>pairs(seriesTypes)],['title','Title','string'],['network','Network','array',found(x=>x.network)],...common.after,
  ['nextAiring','Next airing','date'],['previousAiring','Previous airing','date'],['seasonCount','Season count','number'],['episodeProgress','Episode progress','number'],['rootFolderPath','Root folder path','exact',found(x=>x.rootFolderPath)],['averageSizePerEpisode','Average size per episode','number','bytes'],['releaseTypes','Release types','array',()=>pairs(releaseTypeNames)],['episodeFileQualities','Episode file qualities','array',fileQualities('episodeFileQualities')],
  ['ratings','Rating','number'],['ratingVotes','Rating votes','number'],['useSceneNumbering','Scene numbering','exact',yesNo],['hasMissingSeason','Has missing season','exact',yesNo],['seasonsMonitoredStatus','Seasons monitored','exact',portions],['episodesMonitoredStatus','Episodes monitored','exact',portions]]
}
// End of library rules
const shortDay=v=>v?day(v):''
// A long list shows its first three, and all of them when pointed at.
function few(values,all=false){const s=el('span',!all&&values.length>3?values.slice(0,3).join(', ')+'...':values.join(', '));s.title=values.join(', ');return values.length?raw(s):''}
function tick(on){const box=el('input');box.type='checkbox';box.checked=!!on;box.disabled=true;return box}
const countries=new Map()
function countryName(x){
 const code=x.row.country,locale=prefs.locale||'en'
 if(!code)return x.originalCountry
 if(!countries.has(locale))countries.set(locale,new Intl.DisplayNames([locale],{type:'region',fallback:'code'}))
 return countries.get(locale).of(code)
}
const newest=x=>x.seasons?.reduce((a,b)=>b.seasonNumber>a.seasonNumber?b:a,x.seasons[0]),of=(done,total)=>(done||0)+' / '+(total||0)
// How each column shows a title. The second part says that the text is a name, which is never translated.
const cells={
 kind:[x=>{const tv=x.row.kind==='series';return block('typeicon '+(tv?'sky':'gold'),icon(tv?'Series':'Movies'),el('small',tv?'Series':'Movie'))}],
 status:[x=>block('statuscell',monitorButton(x.monitored,()=>x.row.kind==='series'?change('group',{title:x.row.title,season:'',action:x.monitored?'ignore':'monitor'}):change('toggle',{id:x.row.id})),el('small',releaseStates[x.status]||''))],
 sortTitle:[x=>raw(titleLink(x.row,x.title))],originalTitle:[x=>x.originalTitle,true],
 progress:[x=>x.row.kind==='series'?episodeBar(x):fileBadge(x)],movieStatus:[x=>fileBadge(x)],episodeProgress:[x=>episodeBar(x)],
 collection:[x=>x.collection?.title,true],studio:[x=>x.studio,true],network:[x=>x.network,true],qualityProfileId:[x=>profileName(x.qualityProfileId),true],seriesType:[x=>seriesTypes[x.seriesType]],
 nextAiring:[x=>shortDay(x.nextAiring)||'—'],previousAiring:[x=>shortDay(x.previousAiring)],
 originalCountry:[countryName,true],originalLanguage:[x=>x.originalLanguage?.name],language:[x=>x.language?.name],seasonType:[seasonOrder],
 added:[x=>x.added?.startsWith('0001')?'':shortDay(x.added)],year:[x=>x.year||''],
 inCinemas:[x=>shortDay(x.inCinemas)],digitalRelease:[x=>shortDay(x.digitalRelease)],physicalRelease:[x=>shortDay(x.physicalRelease)],releaseDate:[x=>shortDay(x.releaseDate)],
 runtime:[x=>x.runtime?runtime(x.runtime):''],minimumAvailability:[x=>releaseStates[x.minimumAvailability]],
 seasonCount:[x=>x.statistics?.seasonCount||0],seasonFolder:[x=>tick(x.seasonFolder)],latestSeason:[x=>{const last=newest(x);return last?episodeBar(x,last.statistics):''}],
 episodeCount:[x=>{const {episodeFileCount:done,totalEpisodeCount:total}=x.statistics||{};return block('episodeprogress',el('small',of(done,total)),meter(done||0,total||0))}],
 path:[x=>x.path,true],fileType:[x=>x.row.fileType,true],namingConvention:[x=>x.row.namingConvention?badge('Abnormal','warn'):'Standard'],sizeOnDisk:[x=>size(x.statistics?.sizeOnDisk||0)],averageSizePerEpisode:[x=>{const each=sortValue(x,'averageSizePerEpisode');return each?size(each):''}],
 genres:[x=>few(x.genres||[],true)],keywords:[x=>few(x.keywords||[])],
 tmdbRating:[x=>share(x.ratings?.tmdb?.value)],ratings:[x=>share(x.ratings?.value)],rating:[x=>share(sortValue(x,'rating'))],popularity:[x=>Number(x.popularity||0).toFixed(1)],
 certification:[x=>x.certification,true],releaseGroups:[x=>few(x.statistics?.releaseGroups||[])],releaseTypes:[x=>few((x.statistics?.releaseTypes||[]).map(t=>tr(releaseTypeNames[t]||'Unknown')))],
 movieFileQualities:[x=>few((x.statistics?.movieFileQualities||[]).map(v=>v.name))],episodeFileQualities:[x=>few((x.statistics?.episodeFileQualities||[]).map(v=>v.name))],
 tags:[x=>x.row.tag,true],useSceneNumbering:[x=>tick(x.useSceneNumbering)],monitorNewItems:[x=>x.monitorNewItems==='all'?'All':'None'],
 actions:[(x,{search})=>{
  const tv=x.row.kind==='series',box=tv?showControls(x.row):actions(button('Edit',()=>editTitle(x.row)))
  if(search)box.prepend(button('Search',()=>tv?change('search-series',{title:x.row.title}):change('search-title',{id:x.row.id})))
  return box
 }]
}
function filmState(x){
 const file=x.movieFile
 return file?badge(file.quality?.quality.name||'On disk',file.qualityCutoffNotMet?'blue':'good'):!x.monitored?badge('Unmonitored'):x.isAvailable?badge('Missing','bad'):badge('Not available yet','blue')
}
// In a list, the colour tells whether a title is monitored and the text what is there.
// What is there of a title, the colour that tells whether it is monitored, and how much of a bar that fills.
function fileState(x){
 if(x.queued)return ['Downloading','busy',1]
 const text=x.hasFile?x.movieFile?.quality?.quality.name||'On disk':x.status==='deleted'?'Deleted':x.isAvailable?'Missing':'Not available'
 return [text,x.hasFile?x.monitored?'good':'':x.status==='deleted'?'':!x.monitored?'warn':x.isAvailable?'bad':'blue',1]
}
function episodesState(x,s=x.statistics||{}){
 if(x.queued&&s===x.statistics)return [(s.episodeFileCount||0)+' + '+x.queued+' / '+(s.episodeCount||0),'busy',s.episodeCount?(s.episodeFileCount||0)/s.episodeCount:0]
 const all=!s.episodeCount||s.episodeFileCount===s.episodeCount
 return [of(s.episodeFileCount,s.episodeCount),all?x.status==='ended'?'good':'blue':x.monitored?'bad':'warn',all?1:(s.episodeFileCount||0)/s.episodeCount]
}
const fileBadge=x=>badge(...fileState(x).slice(0,2))
function episodeBar(x,s){const [text,colour,share]=episodesState(x,s);return block('episodeprogress '+colour,el('small',text),meter(share,1))}
// The bar below a poster. Without details it is thin and says nothing.
function posterBar(x,detailed){
 const [text,colour,share]=x.row.kind==='series'?episodesState(x):fileState(x),fill=el('span'),bar=block('posterbar '+colour+(detailed?'':' thin'),fill)
 fill.style.width=share*100+'%'
 if(detailed)bar.append(el('small',text));else bar.title=tr(text)
 return bar
}
// The choices for one kind of title, which this browser remembers.
function libraryChoice(kind){
 let saved;try{saved=JSON.parse(localStorage['library-'+(kind||'all')])}catch{}
 const {sort='sortTitle',down=false,filter='all',search=false,arranged,posters,overview}=saved||{}
 // Before each kind had a view of its own, there was one for all.
 const view=['table','posters','overview'].includes(saved?.view)?saved.view:localStorage.layout==='list'?'table':'posters'
 return {sort:libraryColumns[kind].some(c=>c[0]===sort&&c[3])?sort:'sortTitle',down,filter,search,view,posters:{...usualOptions('posters',kind),...posters},overview:{...usualOptions('overview',kind),...overview},arranged:arrange(libraryColumns[kind],arranged)}
}
function keepChoice(kind,choice){localStorage['library-'+(kind||'all')]=JSON.stringify(choice)}
// The options of the view with posters or the overview, given as name, label and what each is at first.
function pictureOptions(options,choice,save,...more){
 const mine=choice[choice.view],rows=block('seasonlist',...more)
 const check=(name,on,fn)=>{const box=el('input'),label=el('label','','columnname');box.type='checkbox';box.checked=on;box.onchange=()=>{fn(box.checked);save()};label.append(box,el('span',name));return label}
 for(const [key,name] of options){
  if(key==='size'){
   const sizes=select([['small','Small'],['medium','Medium'],['large','Large']],mine.size,v=>{mine.size=v;save()}),label=el('label','','columnname');label.append(el('span',name),sizes);rows.append(block('dashrow',label))
  }else if(key==='showStatuses')rows.append(block('dashrow',el('span',name),block('statuschoice',...['deleted','continuing','upcoming','ended'].map(s=>check(releaseStates[s],mine[key].includes(s),on=>{mine[key]=on?[...mine[key],s]:mine[key].filter(v=>v!==s)})))))
  else rows.append(block('dashrow',check(name,mine[key],on=>{mine[key]=on})))
 }
 popup(choice.view==='posters'?'Poster options':'Overview options',rows)
}
// The titles that are ticked in the select mode, by type and number.
const chosen=new Set()
// The custom filters of films or of series are those of Radarr and Sonarr. Those of both together are Slayarr's.
function ownFilters(kind,data,choice){
 return {fields:filterFields[kind],rows:data.filters,choice,data:async()=>data,save:f=>api('save-library-filter',{kind,...f}),remove:id=>api('delete-library-filter',{kind,id}),keep:()=>keepChoice(kind,choice),again:render}
}
// A box that ticks a title on its poster or overview.
let titleBoxes=[]
function titleBox(x,all,picks){
 const box=el('input');let range=false;box.type='checkbox';box.className='pickmark';box.ariaLabel='Select '+x.title;box.checked=picks.has(x)
 box.onclick=e=>{range=e.shiftKey};box.onchange=()=>{picks.toggle(all,x,box.checked,range);for(const [b,other] of titleBoxes)b.checked=picks.has(other);picks.changed()}
 titleBoxes.push([box,x]);return box
}
// Lists the titles of the library with all its tools.
async function listTitles(gen,kind,{nothing}={}){
 const choice=libraryChoice(kind),view=choice.view,picks=makePicks(chosen,chosenKey);let data,shown=[],mark=()=>{}
 const selected=()=>(data?.rows||[]).filter(picks.has),some=()=>selectMode&&chosen.size?selected():shown,whole=()=>!!data&&some().length===data.rows.length
 const say=(b,text)=>{b.title=b.lastChild.textContent=text},verb=word=>word+(selectMode&&chosen.size?' Selected':choice.filter==='all'&&!q||selectMode?' All':' Filtered')
 tool('Refresh','Update All',()=>whole()?change('update-library',{kind}):eachKind(some(),(of,rows)=>startTask(of,{name:of==='movie'?'RefreshMovie':'RefreshSeries',...idsOf(of,rows)})).then(()=>note('Update started')))
 const refreshTool=$('tools').lastElementChild
 tool('Activity','RSS Sync',async()=>{await startTask(kind||'movie',{name:'RssSync'});note('RSS sync started')})
 let searchTool
 if(kind==='movie'){
  tool('Search','Search All',()=>{
   const rows=some(),start=async()=>{await startTask('movie',{name:'MoviesSearch',...idsOf('movie',rows)});$('modal').close();note('Search started')}
   if(rows.length<=5)return start()
   popup(verb('Search'),el('p','Search for '+titlesCount(rows,kind)+'?'),el('p','This asks every indexer about each of them, and can only be stopped by restarting Slayarr.'),actions(button('Search',start,'primary'),button('Cancel',()=>$('modal').close())))
  });searchTool=$('tools').lastElementChild
 }
 tool('Import','Manual Import',()=>go('Manual Import'))
 tool('Edit',selectMode?'Stop Selecting':'Edit '+({movie:'Movies',series:'Series'}[kind]||'Titles'),async()=>{selectMode=!selectMode;chosen.clear();const y=scrollY;await render();scrollTo(0,y)},selectMode?'on':'')
 let allTool
 if(selectMode){tool('Check','Select All',()=>{const on=!shown.every(picks.has);picks.all(shown,on);keepPictures(draw)});allTool=$('tools').lastElementChild}
 tool('Add','Add Movie',()=>go('Add Movie'));tool('Add','Add Series',()=>go('Add Series'));tool('Import','Library Import',()=>go('Library Import'))
 if(view==='table')displayTools()
 const [index,...queues]=await Promise.all([api('library-index',{kind,overview:view==='overview'?1:''}),...(kind?[kind]:['movie','series']).map(of=>callApp(of,'GET','queue/details').then(rows=>[of,rows]))]);if(gen!==seq)return
 data=index
 const loading=new Map();for(const [of,rows] of queues)for(const x of rows){const key=of+':'+(of==='movie'?x.movieId:x.seriesId);loading.set(key,(loading.get(key)||0)+(x.episodeIds?.length||1))}
 for(const x of data.rows)x.queued=loading.get(chosenKey(x))||0
 const rules=[...libraryFilters[kind].map(f=>({key:f[0],name:f[1],terms:f[2]})),...data.filters.map(f=>({key:'own-'+f.id,name:f.label,terms:f.filters,own:true}))]
 // One that was deleted elsewhere counts no longer.
 if(!rules.some(r=>r.key===choice.filter))choice.filter='all'
 const known=new Set(data.rows.map(chosenKey));for(const key of [...chosen])if(!known.has(key))chosen.delete(key)
 const begins=data.rows.filter(x=>[x.title,x.row.title].some(t=>t.toLowerCase().startsWith(q.toLowerCase())))
 if(!begins.length)return nothing()
 const headings=libraryColumns[kind],rule=()=>rules.find(r=>r.key===choice.filter),fresh=()=>{keepChoice(kind,choice);keepPictures(draw)}
 const sorted=key=>{sortBy(choice,key);fresh()},filtered=key=>{choice.filter=key;fresh()}
 toolMenu('View','Options',()=>{view==='table'?tableOptions({columns:headings,choice,save:fresh},searchOption()):pictureOptions(viewOptions[view][kind],choice,fresh)})
 toolMenu(view==='posters'?'Movies':view==='overview'?'Library':'View','View',()=>[['table','Table'],['posters','Posters'],['overview','Overview']].map(([key,name])=>menuItem(name,view===key&&'✓',()=>{choice.view=key;keepChoice(kind,choice);scrollTo(0,0);return render()})))
 toolMenu('Sort','Sort',()=>librarySorts[kind].map(([key,name])=>menuItem(name,choice.sort===key&&(choice.down?'↓':'↑'),()=>sorted(key))))
 const filterTool=toolMenu('Filter','Filter',()=>filterItems(rules,choice,filtered,ownFilters(kind,data,choice)))
 function searchOption(){
  const search=el('input'),wanted=el('label','','columnname');search.type='checkbox';search.checked=choice.search
  search.onchange=()=>{choice.search=search.checked;fresh()};wanted.append(search,el('span','Show search'));return wanted
 }
 const bar=selectMode?selectBar(kind,selected):null
 mark=()=>{
  say(refreshTool,verb('Update'));if(searchTool){say(searchTool,verb('Search'));searchTool.disabled=!some().length}
  if(allTool)say(allTool,shown.length&&shown.every(picks.has)?'Unselect All':'Select All')
  bar?.mark()
 }
 // A button that ends its work is enabled again, so this comes after it as well.
 picks.changed=()=>{mark();setTimeout(mark)}
 function draw(){
  posterObserver.disconnect();titleBoxes=[];$('results').replaceChildren();$('paging').replaceChildren()
  filterTool.classList.toggle('on',choice.filter!=='all')
  shown=sortTitles(filterTitles(begins,rule().terms),choice.sort,choice.down)
  picks.changed()
  if(!shown.length){empty('Nothing matches this filter','Choose another filter to see more titles.',button('Show all',()=>filtered('all'),'primary'));if(bar)$('paging').append(bar.bar);return}
  const ticks=selectMode?picks:undefined
  const list=view==='posters'?drawPosters(shown,kind,choice,ticks):view==='overview'?drawOverview(shown,kind,choice,ticks):listTable({columns:headings,choice:selectMode?{...choice,arranged:choice.arranged.filter(c=>c[0]!=='actions')}:choice,cells,rows:shown,picks:ticks,sorted,long:'page'})
  $('paging').append(libraryFooter(kind,shown),letterBar(shown,list,choice));if(bar)$('paging').append(bar.bar)
 }
 draw()
}
// The buttons that a poster shows when pointed at, and that the overview always has.
function titleButtons(x,search){
 const {kind,tmdb}=x.row,tv=kind==='series',list=[]
 const add=(glyph,name,fn)=>{const b=button('',fn,'',glyph);b.title=b.ariaLabel=tr(name);list.push(b)}
 if(tmdb)add('Refresh','Refresh TMDB',()=>stay('tmdb-refresh',{kind,id:tmdb}))
 if(search)add('Search','Search',()=>tv?stay('search-series',{title:x.row.title}):stay('search-title',{id:x.row.id}))
 add('Edit','Edit',()=>editTitle(x.row))
 return actions(...list)
}
function picture(x,statuses){
 const cover=x.images?.find(i=>i.coverType==='poster')?.remoteUrl,frame=block('posterframe'),to=titleLink(x.row,''),art=poster({kind:x.row.kind,poster:cover?'/'+cover.split('/').pop():''})
 // The title shows until there is a picture.
 art.prepend(raw(el('strong',x.title,'postertitle')));to.append(art);to.title=x.title;to.ariaLabel=x.title;frame.append(raw(to))
 if(statuses.includes(x.status))frame.append(el('span',releaseStates[x.status],'postermark '+x.status))
 return frame
}
const lineNames=Object.fromEntries([...libraryColumns.series,...libraryColumns.movie,...libraryColumns['']].map(c=>[c[0],c[1]])),datedLines=['added','inCinemas','digitalRelease','physicalRelease','releaseDate','previousAiring']
// One detail of a title below its poster or beside its overview, or nothing if the title lacks it.
function detail(x,key){
 if(key==='title')return raw(el('strong',x.title))
 if(key==='monitored')return el('span',x.monitored?'Monitored':'Unmonitored')
 if(key==='seasonCount'){const n=x.statistics?.seasonCount||0;return el('span',n===1?'1 season':n?n+' seasons':'No seasons')}
 if(key==='nextAiring'&&!x.nextAiring||key==='tmdbRating'&&!x.ratings?.tmdb||key==='ratings'&&!x.ratings?.value||key==='sizeOnDisk'&&x.row.kind==='series'&&!x.statistics?.sizeOnDisk)return
 const [show,name]=cells[key],v=show(x,{});if(!v)return
 const line=el('span');line.title=tr(lineNames[key])
 if(datedLines.includes(key))line.append(tr(lineNames[key])+': ')
 line.append(v);return name?raw(line):line
}
const facts=(x,keys)=>keys.map(key=>detail(x,key)).filter(Boolean)
const acrossOf=new WeakMap(),posterWidths=new ResizeObserver(changes=>{for(const {target,contentRect} of changes)target.style.gridTemplateColumns='repeat('+postersAcross(contentRect.width,acrossOf.get(target),innerWidth<=768)+',minmax(0,1fr))'})
function drawPosters(rows,kind,choice,picks){
 const mine=choice.posters,grid=block('posters shelf'),keys=linesOf('posters',kind,mine,choice.sort)
 acrossOf.set(grid,mine.size);$('results').append(grid);posterWidths.disconnect();posterWidths.observe(grid)
 return longList(grid,rows.length,{view:'posters',blank:()=>block('covercard waiting'),fill(n,card){
  const x=rows[n],frame=picture(x,mine.showStatuses||['deleted']),tools=titleButtons(x,mine.showSearchAction);tools.className+=' postertools';frame.append(tools)
  if(picks)frame.append(titleBox(x,rows,picks))
  card.append(frame,posterBar(x,mine.detailedProgressBar),...facts(x,keys))
 }})
}
function drawOverview(rows,kind,choice,picks){
 const mine=choice.overview,keys=linesOf('overview',kind,mine,choice.sort),list=block('overviews '+mine.size)
 $('results').append(list)
 return longList(list,rows.length,{view:'overview',blank:()=>block('overviewrow waiting'),fill(n,line){
  const x=rows[n],name=raw(titleLink(x.row,x.title)),about=raw(titleLink(x.row,plain(x.overview)));name.className='overviewname';about.className='synopsis'
  const frame=picture(x,x.row.kind==='series'?Object.keys(releaseStates):['deleted']);if(picks)frame.append(titleBox(x,rows,picks))
  line.append(block('overviewposter',frame,posterBar(x,mine.detailedProgressBar)),
   block('overviewtext',block('overviewhead',name,titleButtons(x,mine.showSearchAction)),about,block('overviewfacts',...facts(x,keys))))
 }})
}
