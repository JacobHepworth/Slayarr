// Settings pages. Each section is one form, whose fields may come from several parts of the settings.
// A field is [section, key, label, choices or type, more]. `when` says from the form's values whether it counts at
// all, and `tell` gives lines that change with them, each as text or [text, a warning].
function settingGroup(title,sources,fields,{caption,changed,late,under=$('panel')}={}){
 const named=fields.map(x=>{const [section,key]=x;return [x,x[4]?.name||key]}),plain=v=>typeof v==='boolean'?Number(v):v
 const f=settingsForm(title,named.map(([[section,key,label,type,more={}],name])=>{
  const v=sources[section][key],kind=typeof v
  return [name,label,plain(v),kind==='boolean'?addYes:type||(kind==='number'?'number':'text'),kind==='number'&&!Array.isArray(type),{...helpFor(section,key),...more}]
 }),async d=>{
  const bodies={}
  for(const [[section,key],name] of named){const old=typeof sources[section][key];(bodies[section]??={})[key]=old==='boolean'?d[name]==='1':old==='number'?Number(d[name]):d[name]}
  for(const [section,body] of Object.entries(bodies))await storePreferences(section,body)
 }),labels=new Map(named.map(([,name])=>[name,f.elements[name].closest('label')])),needs=new Map(named.map(([,name])=>[name,f.elements[name].required]))
 const look=()=>{
  const d=f.read()
  for(const [[,,,,more={}],name] of named){
   const label=labels.get(name)
   if(more.when){const on=!!more.when(d);label.hidden=!on;f.elements[name].required=on&&needs.get(name)}
   if(more.tell)liveLines(label,more.tell(d))
  }
  changed?.(f,d,labels)
 }
 for(const type of ['input','change'])f.addEventListener(type,look)
 // All of its fields are for advanced use, so its heading waits with them.
 const heading=[el('h3',title),...caption?[el('p',caption)]:[]];if(late)for(const n of heading)n.className='later'
 under.append(...heading,f);look();return f
}
function liveLines(label,lines){
 for(const n of label.querySelectorAll('.live'))n.remove()
 label.append(...[lines||[]].flat().filter(Boolean).map(x=>{const [text,warn]=Array.isArray(x)?x:[x];return raw(el('small',text,'live'+(warn?' warn':'')))}))
}

const addRootFolder=()=>popup('Add Root Folder',form([['kind','For','movie',[['movie','Movies'],['series','Series']]],['path','Existing folder under media','media/','folder',true]],'Add',v=>change('register-root',{...v,path:v.path.trim().replace(/\/+$/,'')})))
// Names of files and folders
const colonChoices=['Delete','Replace with Dash','Replace with Space Dash','Replace with Space Dash Space','Smart Replace']
const mediaTokens=[['{MediaInfo Simple}','x264 DTS'],['{MediaInfo Full}','x264 DTS [DE]',1],['{MediaInfo AudioCodec}','DTS'],['{MediaInfo AudioChannels}','5.1'],['{MediaInfo AudioLanguages}','[DE]',1,2],['{MediaInfo AudioLanguagesAll}','[EN]',1],['{MediaInfo SubtitleLanguages}','[EN+DE]',1],['{MediaInfo VideoCodec}','x264'],['{MediaInfo VideoBitDepth}','10'],['{MediaInfo VideoDynamicRange}','HDR'],['{MediaInfo VideoDynamicRangeType}','HLG']]
const mediaNotes=['A list of languages after a colon keeps only those, as in :EN+DE. With a minus, as in :-DE, that language is left out. A plus at the end, as in :EN+, shows that there are others.','Left out if the sound is only in English. {MediaInfo AudioLanguagesAll} also names it then.']
const qualityTokens=[['{Quality Full}','Bluray-1080p Proper'],['{Quality Title}','Bluray-1080p']]
const cutNote=what=>'A number after a colon sets the most bytes it may take, as in {'+what+':30}. With a minus, as in {'+what+':-30}, the beginning is cut instead of the end.'
const formatNote='Names one custom format, if the file has it. Write its name in place of FormatName.'
const movieTokens=file=>[
 ...file?[['File names','Replaces the whole name.',[
  ['{Movie Title} ({Release Year}) - {Edition Tags }{[Custom Formats]}{[Quality Full]}{-Release Group}','The Weather - Summer Rain (2025) - Extended Edition [Surround Sound x264][Bluray-1080p Proper]-Example'],
  ['{Movie CleanTitle} {Release Year} - {Edition Tags }{[Custom Formats]}{[Quality Full]}{-Release Group}','The Weather Summer Rain 2025 - Extended Edition [Surround Sound x264][Bluray-1080p Proper]-Example'],
  ['{Movie.CleanTitle}{.Release.Year}{.Edition.Tags}{.Custom.Formats}{.Quality.Full}{-Release Group}','The.Weather.Summer.Rain.2025.Extended.Edition.Surround.Sound.x264.Bluray-1080p.Proper-Example']],[],true]]:[],
 ['Movie','',[['{Movie Title}',"The Weather's End",1],['{Movie Title:DE}','Das Ende des Wetters',1],['{Movie CleanTitle}','The Weathers End',1],['{Movie CleanTitle:DE}','Das Ende des Wetters',1],['{Movie TitleThe}',"Weather's End, The",1],['{Movie CleanTitleThe}','Weathers End, The',1],['{Movie OriginalTitle}','Sommerregen',1],['{Movie CleanOriginalTitle}','Sommerregen',1],['{Movie TitleFirstCharacter}','W'],['{Movie TitleFirstCharacter:DE}','D'],['{Movie Collection}','The Weather Collection',1],['{Movie CollectionThe}','Weather Collection, The',1],['{Movie CleanCollectionThe}','Weather Collection, The',1],['{Movie Certification}','PG'],['{Release Year}','2025']],[cutNote('Movie Title')]],
 ['Movie ID','',[['{ImdbId}','tt0000001'],['{TmdbId}','1']]],
 ...file?[['Quality','',qualityTokens],['Media info','',[...mediaTokens,['{MediaInfo 3D}','3D']],mediaNotes],['Release group','',[['{Release Group}','Example',1]],[cutNote('Release Group')]],['Edition','',[['{Edition Tags}','Extended Edition',1]],[cutNote('Edition Tags')]],['Custom formats','',[['{Custom Formats}','Surround Sound x264'],['{Custom Format:FormatName}','Surround Sound',1]],[formatNote]],['Original','',[['{Original Title}','The.Weather.Summer.Rain.2025.1080p.BluRay.DTS.x264-Example'],['{Original Filename}','the weather summer rain 1080p x264-example']]]]:[]]
const seriesTokens=({season,seasonTitle,episode,daily,anime}={})=>[
 ...episode?[['Presets','Replaces the whole name.',[
  ...daily?[['{Series TitleYear} - {Air-Date} - {Episode CleanTitle} {Quality Full}',"The Fjord's End! (2025) - 2025-10-30 - First Light WEBDL-1080p Proper"],['{Series.CleanTitleYear}.{Air.Date}.{Episode.CleanTitle}.{Quality.Full}','The.Fjords.End!.2025.2025.10.30.First.Light.WEBDL-1080p.Proper']]:[],
  ...anime?[['{Series TitleYear} - S{season:00}E{episode:00} - {absolute:000} - {Episode CleanTitle} {Quality Full}',"The Fjord's End! (2025) - S01E01 - 001 - First Light WEBDL-1080p Proper"],['{Series TitleYear} - {season:0}x{episode:00} - {absolute:000} - {Episode CleanTitle} {Quality Full}',"The Fjord's End! (2025) - 1x01 - 001 - First Light WEBDL-1080p Proper"],['{Series.CleanTitleYear}.S{season:00}E{episode:00}.{absolute:000}.{Episode.CleanTitle}.{Quality.Full}','The.Fjords.End!.2025.S01E01.001.First.Light.WEBDL-1080p.Proper']]:[],
  ['{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle} {Quality Full}',"The Fjord's End! (2025) - S01E01 - First Light WEBDL-1080p Proper"],['{Series TitleYear} - {season:0}x{episode:00} - {Episode CleanTitle} {Quality Full}',"The Fjord's End! (2025) - 1x01 - First Light WEBDL-1080p Proper"],['{Series.CleanTitleYear}.S{season:00}E{episode:00}.{Episode.CleanTitle}.{Quality.Full}','The.Fjords.End!.2025.S01E01.First.Light.WEBDL-1080p.Proper']],[],true]]:[],
 ['Series','',[['{Series Title}',"The Fjord's End!",1],['{Series CleanTitle}','The Fjords End!',1],['{Series TitleYear}',"The Fjord's End! (2025)",1],['{Series CleanTitleYear}','The Fjords End! 2025',1],['{Series TitleWithoutYear}',"The Fjord's End!",1],['{Series CleanTitleWithoutYear}','The Fjords End!',1],['{Series TitleThe}',"Fjord's End!, The",1],['{Series CleanTitleThe}','Fjords End!, The',1],['{Series TitleTheYear}',"Fjord's End!, The (2025)",1],['{Series CleanTitleTheYear}','Fjords End!, The 2025',1],['{Series TitleTheWithoutYear}',"Fjord's End!, The",1],['{Series CleanTitleTheWithoutYear}','Fjords End!, The',1],['{Series TitleFirstCharacter}','F',1],['{Series Year}','2025']],[cutNote('Series Title')]],
 ['Series ID','',[['{ImdbId}','tt0000001'],['{TvdbId}','2'],['{TmdbId}','1'],['{TvMazeId}','Stays empty, because TMDB does not know it']]],
 ...season||seasonTitle?[['Season','',[['{season:0}','1'],['{season:00}','01'],...seasonTitle?[['{Season Title}','Part 1!'],['{Season CleanTitle}','Part 1']]:[]]]]:[],
 ...episode?[['Episode','',[['{episode:0}','1'],['{episode:00}','01']]],['Air date','',[['{Air-Date}','2025-10-30'],['{Air Date}','2025 10 30']]],...anime?[['Absolute episode number','',[['{absolute:0}','1'],['{absolute:00}','01'],['{absolute:000}','001']]]]:[],
  ['Episode title','',[['{Episode Title}',"The Morning's Light",1],['{Episode CleanTitle}','The Mornings Light',1]],[cutNote('Episode Title')+' Long titles are also cut to what the drive allows.']],['Quality','',qualityTokens],['Media info','',mediaTokens,mediaNotes],
  ['Other','',[['{Release Group}','Example',1],['{Custom Formats}','Surround Sound x264'],['{Custom Format:FormatName}','Surround Sound',2],...anime?[['{Release Hash}','ABCDEFGH']]:[]],[cutNote('Release Group'),formatNote]],['Original','',[['{Original Title}','The.Fjords.End.S01E01.1080p.WEB-DL.x264-Example'],['{Original Filename}','the fjords end s01e01 1080p-example']]]]:[]]
// Puts tokens into a field of the page. What the window shows is what it inserts.
function tokenWindow(field,file,groups){
 const input=el('input'),list=el('div'),separator=select([[' ','Space ( )'],['.','Period (.)'],['_','Underscore (_)'],['-','Dash (-)']],' '),letters=select([['title','Default Case'],['lower','Lowercase'],['upper','Uppercase']],'title')
 input.name='format';separator.name='separator';letters.name='case';input.value=field.value
 const give=()=>{field.value=input.value;for(const type of ['input','change'])field.dispatchEvent(new Event(type,{bubbles:true}))}
 input.oninput=give
 const put=(token,whole)=>{
  const from=input.selectionStart??input.value.length,to=input.selectionEnd??from
  input.value=whole?token:input.value.slice(0,from)+token+input.value.slice(to)
  const at=whole?token.length:from+token.length;input.selectionStart=at;input.selectionEnd=at;give()
 }
 const draw=()=>{
  const spaced=text=>text.replaceAll(' ',separator.value),cased=text=>letters.value==='lower'?text.toLowerCase():letters.value==='upper'?text.toUpperCase():text
  list.replaceChildren(...groups.flatMap(([name,hint,tokens,notes=[],whole])=>[el('h3',name),hint?el('p',hint):'',raw(block('choicegrid'+(tokens.some(t=>t[0].length>40)?' wide':''),...tokens.map(([token,example,...marks])=>{
   const text=cased(spaced(token)),b=button('',()=>put(text,whole),'choice token')
   b.append(el('strong',text),el('small',(whole||!/^Stays/.test(example)?cased(spaced(example)):example)+marks.map(m=>' '+'¹²'[m-1]).join('')));return b
  }))),...notes.map((n,i)=>el('p',(tokens.some(t=>t.length>2)?'¹²'[i]+' ':'')+n))]))
 }
 separator.onchange=letters.onchange=draw;draw()
 const f=el('form','','fields'),labelled=(name,x)=>{const l=el('label',name);l.append(x);return l};f.onsubmit=e=>e.preventDefault()
 f.append(labelled('Name',input),labelled('Separator',separator),labelled('Capitalization',letters))
 popup(file?'File Name Tokens':'Folder Name Tokens',f,el('p','Choose a token to add it to the name where the cursor is.'),list,actions(button('Close',()=>$('modal').close())));widen()
}
// `formats` are the fields that hold names: [key, label, the examples to show, whether it names a file, its tokens, when].
function namingGroup(kind,title,caption,own,before,formats,after=[]){
 const section=kind==='movie'?'movienaming':'naming',sources={[section]:own};let timer,turn=0,asked=''
 const show=(labels,got)=>{for(const [key,,shown] of formats)liveLines(labels.get(key),shown.map(([name,label])=>got[name]?label+': '+got[name]:[label==='Example'?'Invalid format':label+': Invalid format',true]))}
 const ask=async(d,labels)=>{
  const mine=++turn,flags=Object.fromEntries(Object.entries(d).map(([k,v])=>[k,typeof own[k]==='boolean'?String(v==='1'):v]))
  const got=await callApp(kind,'GET','config/naming/examples',{query:{id:1,...flags}});if(mine===turn)show(labels,got)
 }
 const f=settingGroup(title,sources,[...before,...formats.map(([key,label,,,,when])=>[key,label,'text',{when}]),...after].map(x=>[section,...x]),{caption,changed:(f,d,labels)=>{
  const now=JSON.stringify(d);if(now===asked)return
  const first=!asked;asked=now;clearTimeout(timer)
  timer=setTimeout(()=>run(()=>ask(d,labels)),first?0:600)
 }})
 for(const [key,label,,file,tokens] of formats){const b=button('?',()=>tokenWindow(f.elements[key],file,tokens));b.title=b.ariaLabel=label+': tokens';f.elements[key].after(b)}
 return f
}

async function mediaManagement(gen){
 const [films,series,p,o,roots]=await Promise.all([callApp('movie','GET','config/naming'),callApp('series','GET','config/naming'),api('preferences'),api('options'),Promise.all(['movie','series'].map(kind=>callApp(kind,'GET','rootfolder')))]);if(gen!==seq)return
 const {media,movies}=p,sources={mediamanagement:media,movies},one='Example'
 settingsTools();$('panel').append(el('h1','Media Management'))
 namingGroup('movie','Movie Naming','How files and folders of movies are named. Files that are already there keep their names until you rename them.',films,
  [['renameMovies','Rename Movies'],['replaceIllegalCharacters','Replace Illegal Characters'],['colonReplacementFormat','Colon Replacement',['delete','dash','spaceDash','spaceDashSpace','smart'].map((v,i)=>[v,colonChoices[i]]),{when:d=>d.replaceIllegalCharacters==='1'}]],
  [['standardMovieFormat','Standard Movie Format',[['movieExample','Movie']],true,movieTokens(true),d=>d.renameMovies==='1'],['movieFolderFormat','Movie Folder Format',[['movieFolderExample',one]],false,movieTokens(false)]])
 const renamed=d=>d.renameEpisodes==='1',several=[['singleEpisodeExample','Single episode'],['multiEpisodeExample','Several episodes']]
 namingGroup('series','Episode Naming','How files and folders of episodes are named.',series,
  [['renameEpisodes','Rename Episodes'],['replaceIllegalCharacters','Replace Illegal Characters'],['colonReplacementFormat','Colon Replacement',[...colonChoices,'Custom'].map((v,i)=>[i,v]),{when:d=>d.replaceIllegalCharacters==='1'}],['customColonReplacementFormat','Custom Colon Replacement','text',{when:d=>d.replaceIllegalCharacters==='1'&&d.colonReplacementFormat==='5'}]],
  [['standardEpisodeFormat','Standard Episode Format',several,true,seriesTokens({season:1,episode:1}),renamed],['dailyEpisodeFormat','Daily Episode Format',[['dailyEpisodeExample',one]],true,seriesTokens({season:1,episode:1,daily:1}),renamed],
   ['animeEpisodeFormat','Anime Episode Format',[['animeEpisodeExample','Single episode'],['animeMultiEpisodeExample','Several episodes']],true,seriesTokens({season:1,episode:1,anime:1}),renamed],
   ['seriesFolderFormat','Series Folder Format',[['seriesFolderExample',one]],false,seriesTokens()],['seasonFolderFormat','Season Folder Format',[['seasonFolderExample',one]],false,seriesTokens({season:1,seasonTitle:1})],['specialsFolderFormat','Specials Folder Format',[['specialsFolderExample',one]],false,seriesTokens({season:1,seasonTitle:1})]],
  [['multiEpisodeStyle','Multi Episode Style',[['Extend','S01E01-02-03'],['Duplicate','S01E01.S01E02'],['Repeat','S01E01E02E03'],['Scene','S01E01-E02-E03'],['Range','S01E01-03'],['Prefixed Range','S01E01-E03']].map(([v,hint],i)=>[i,v+' ('+hint+')'])]])
 const m=(key,label,type,more)=>['mediamanagement',key,label,type,more],f=(key,label,type,more)=>['movies',key,label,type,more],levels=[8,12,24]
 settingGroup('Folders',sources,[f('createEmptyMovieFolders','Create Empty Movie Folders'),m('createEmptySeriesFolders','Create Empty Series Folders'),m('deleteEmptyFolders','Delete Empty Folders')],{caption:'When folders of titles are made and removed.'})
 settingGroup('Importing',sources,[
  m('episodeTitleRequired','Episode Title Required',[['always','Always'],['bulkSeasonReleases','Only for Bulk Season Releases'],['never','Never']]),
  m('skipFreeSpaceCheckWhenGrabbing','Skip Free Space Check When Grabbing'),m('skipFreeSpaceCheckWhenImporting','Skip Free Space Check When Importing'),m('minimumFreeSpaceWhenImporting','Minimum Free Space (MB)','number',{min:100}),
  m('copyUsingHardlinks','Use Hardlinks instead of Copy'),m('useScriptImport','Import Using Script'),m('scriptImportPath','Import Script Path','folder',{when:d=>d.useScriptImport==='1'}),
  m('importExtraFiles','Import Extra Files'),m('extraFileExtensions','Extra File Extensions','text',{when:d=>d.importExtraFiles==='1'}),m('userRejectedExtensions','Additional Rejected File Extensions'),
  m('seasonPackUpgrade','Allow Season Pack Upgrades',[['all','All'],['threshold','Threshold'],['any','Any']],{tell:d=>d.seasonPackUpgrade==='any'&&[['One better episode is enough for a season pack to be grabbed. This counts for everything that is grabbed automatically.',true]]}),
  m('seasonPackUpgradeThreshold','Season Pack Upgrade Threshold (%)','number',{min:0,max:100,step:'any',when:d=>d.seasonPackUpgrade==='threshold',tell:d=>{const n=Number(d.seasonPackUpgradeThreshold);return n>=0&&n<=100&&'Examples: '+levels.map(all=>Math.ceil(n*all/100-1e-9)+' of '+all+' episodes').join(', ')}})
 ],{caption:'How finished downloads come into the library.'})
 $('panel').append(el('h3','Content Detection'),el('p','Checks of finished downloads before they are imported.'),el('h4','Adult Content'),el('p','Before a download is imported, pictures from the whole video are checked for adult content. If too many are flagged, you get a warning and the file waits until you import it with Manual Import. The check runs on this computer and sends nothing anywhere. It can be wrong in both directions, and it takes a few seconds to minutes for each file.'),
 el('p',o.image_model?'A model is installed in the folder classifier.':'Slayarr comes without a model. Put one of your choice in the folder classifier, inside the data folder: an image classifier in ONNX format, named model.onnx, with its config.json and, if there is one, preprocessor_config.json. Check that its licence suits you. On a NAS, choose a small one.'),
 settingsForm('images',[['image_check','Detect adult content before import',Number(!!o.image_check),addYes],['image_share','Warn from this share of flagged pictures (percent)',String(o.image_share),'number',true,{min:1,max:100,help:'Ordinary films can have single scenes that are flagged. A lower number is stricter.'}]],d=>api('configure',d)))
 $('panel').append(el('h4','Match Verification'),el('p','Before an episode is imported, its screenshot from TMDB is looked for in the video. If it is not there, you get a warning and the file waits until you import it with Manual Import. Episodes without a screenshot are imported as usual. Some screenshots are promotional pictures that never appear in the episode, so a warning does not prove that a file is wrong.'),settingsForm('screens',[['screen_check','Compare episodes with their screenshots before import',Number(!!o.screen_check),addYes,false,{help:'Needs no model. A file without a quick match is searched completely, which can take many minutes.'}]],d=>api('configure',d)))
 settingGroup('File Management',sources,[
  f('autoUnmonitorPreviouslyDownloadedMovies','Unmonitor Deleted Movies'),m('autoUnmonitorPreviouslyDownloadedEpisodes','Unmonitor Deleted Episodes'),
  m('downloadPropersAndRepacks','Propers and Repacks',[['preferAndUpgrade','Prefer and Upgrade'],['doNotUpgrade','Do not Upgrade Automatically'],['doNotPrefer','Do not Prefer']],{tell:d=>d.downloadPropersAndRepacks==='doNotPrefer'&&[['Give propers and repacks a score with custom formats if they should still replace files.',true]]}),
  m('enableMediaInfo','Analyse Video Files'),m('rescanAfterRefresh','Rescan Folder after Refresh',[['always','Always'],['afterManual','After Manual Refresh'],['never','Never']]),
  f('fileDate','Change File Date of Movies',[['none','None'],['cinemas','In Cinemas Date'],['release','Physical Release Date']],{name:'movie.fileDate'}),m('fileDate','Change File Date of Episodes',[['none','None'],['localAirDate','Local Air Date'],['utcAirDate','UTC Air Date']],{name:'series.fileDate'}),
  m('recycleBinCleanupDays','Recycling Bin Cleanup (days)','number',{min:0})
 ],{caption:'What happens to files in the library. Removed files stay in their folder under another name, where Library → Recycle Bin can restore them.'})
 settingGroup('Permissions',sources,[m('setPermissionsLinux','Set Permissions'),m('chmodFolder','chmod Folder'),m('chownGroup','chown Group')],{caption:'Rights of imported files and folders.',late:true})
 const place=path=>path.replace(/^.*?\/(?=media(?:\/|$))/,'')
 $('results').append(el('h2','Root Folders'),el('p','The folders that hold your titles. Removing one from this list leaves its files and titles as they are.'))
 roots.forEach((list,n)=>{
  const kind=n?'series':'movie'
  $('results').append(el('h3',n?'Series':'Movies'))
  table(['Path','Free Space','Unmapped Folders','Actions'],list,r=>{
   const count=r.unmappedFolders?.length||0,path=place(r.path)
   return [block('labels',r.accessible?raw(link(path,()=>go('Library Import',path,kind))):raw(el('span',path)),r.accessible?r.isEmpty?badge('Empty','warn'):'':badge('Unavailable','bad')),r.accessible&&r.freeSpace!=null?size(r.freeSpace):'—',
    count?button(count+(count===1?' folder':' folders')+' to import',()=>popup('Unmapped Folders',raw(el('p',path)),...r.unmappedFolders.map(x=>raw(block('dashrow',link(x.name,()=>{$('modal').close();go('Files',place(x.path))})))),actions(button('Import',()=>{$('modal').close();go('Library Import',path,kind)},'primary')))):r.accessible?'Nothing to import':'—',
    r.id===1&&list.length===1?badge('Default'):button('Remove',()=>leave('root folder',path,'unregister-root',{kind,id:r.id},'Its files and titles stay as they are.'))]
  })
 })
 $('results').append(actions(button('Add Root Folder',addRootFolder,'primary'),button('Library Import',()=>go('Library Import')),button('Browse Media',()=>go('Files','media'))))
}
