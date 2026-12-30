// Settings → Profiles and Quality.
// Which qualities to take, how long to wait, which words a release may have, and its languages.
const partName=x=>x.quality?x.quality.name:x.name,partKey=x=>x.quality?x.quality.id:x.id
// Fields that only count together with others. Those that do not count are hidden.
function showWhen(f,rules){
 const look=()=>{const d=f.read();for(const [name,when] of Object.entries(rules)){const x=f.elements[name],on=!!when(d);x.closest('label').hidden=!on;if(x.type==='number')x.required=on}}
 for(const type of ['input','change'])f.addEventListener(type,look)
 look();return f
}
// Puts rows in another order by dragging them. `place` gets where a row was and where it goes.
function dragRows(rows,place){
 let held
 rows.forEach((row,n)=>{
  row.draggable=true;row.ondragstart=e=>{held=n;e.dataTransfer.effectAllowed='move';e.dataTransfer.setData('text/plain',String(n))}
  row.ondragover=e=>{if(held!==undefined)e.preventDefault()};row.ondragend=()=>{held=undefined}
  row.ondrop=e=>{e.preventDefault();const from=held;held=undefined;if(from!==undefined&&from!==n)run(()=>place(from,n))}
 })
}
const movers=(name,n,count,move)=>[-1,1].map(by=>{const b=button(by<0?'↑':'↓',()=>move(n,n+by));b.ariaLabel=b.title='Move '+name+(by<0?' up':' down');b.disabled=n+by<0||n+by>=count;return b})

const sizeNames=['minSize','preferredSize','maxSize']
// What a size per minute means for an hour of video.
const hourly=([min,,max])=>'One hour: '+(min?size(min*60*2**20):'0')+' to '+(max?size(max*60*2**20):'unlimited')
async function qualityProfileEditor(data,given,copy){
 const i=structuredClone(given||{...data.template,name:''}),id=copy||!given?'':given.id
 const [shared,own]=await Promise.all([api('quality-limits',{id:0}),api('quality-limits',{id:given?.id||0})])
 const limits=rows=>new Map(rows.map(r=>[r.film,sizeNames.map(k=>r[k]??null)])),before=limits(id?own:shared),sizes=limits(own)
 // Worst first is how profiles are stored. People read them best first.
 const items=i.items.toReversed(),weights=i.formatItems.toSorted((a,b)=>b.score-a.score||a.name.localeCompare(b.name)),scored=weights.length>0
 if(copy)i.name+=' - Copy'
 const f=form([['name','Name',i.name,'text',true],
  ['upgrades','Upgrades Allowed',Number(i.upgradeAllowed),addYes,false,{help:'Otherwise the first file that is good enough stays'}],
  ['cutoff','Upgrade Until',i.cutoff,[],false,{help:'Once a title has this quality, no better one is looked for'}],
  ['score','Minimum Custom Format Score',i.minFormatScore,'number',true,{help:'Releases with a lower score are refused'}],
  ['until','Upgrade Until Custom Format Score',i.cutoffFormatScore,'number',true,{help:'Once the quality and this score are reached, no better release is looked for'}],
  ['step','Minimum Custom Format Score Increment',i.minUpgradeFormatScore,'number',true,{min:1,help:'How much better the score must be if the quality stays the same'}],
  ['language','Language of Movies',i.language.id,data.languages.map(l=>[l.id,l.name]),false,{help:'Movies only. Releases in other languages are refused.'}],
  'Custom Formats',...weights.map(w=>['weight'+w.format,w.name,w.score,'number',true,{step:1}])],'Save',d=>{
   for(const x of items.flatMap(x=>x.quality?[x]:x.items))checkSizes(partName(x),sizes.get(partKey(x))||[])
   const changed=[...sizes].filter(([q,v])=>String(v)!==String(before.get(q))).map(([q,v])=>[q,Object.fromEntries(sizeNames.map((k,n)=>[k,v[n]]))])
   return change('save-quality',{id,body:JSON.stringify({name:d.name,cutoff:Number(d.cutoff),upgradeAllowed:d.upgrades==='1',minFormatScore:Number(d.score),cutoffFormatScore:Number(d.until),minUpgradeFormatScore:Number(d.step)||1,language:{id:Number(d.language)},formatItems:weights.map(w=>({format:w.format,name:w.name,score:Number(d['weight'+w.format])})),items:items.toReversed(),sizes:Object.fromEntries(changed)})})
  })
 const list=el('div','','qualityorder'),order=el('input'),tabs=el('div','','actions'),hint=el('p')
 // Tells whether something in the list changed, for the question before the window closes.
 order.type='hidden';order.name='order'
 const keep=()=>{order.value=JSON.stringify([items.map(x=>[partKey(x),partName(x),x.allowed,x.items.map(partKey)]),[...sizes]])}
 let split=null,mode='choose'
 const move=(from,to)=>{items.splice(to,0,...items.splice(from,1));draw()},onlyFilms=x=>data.films.includes(x.quality?.id)?badge('Movies only'):''
 const dissolve=x=>{split=x;items.splice(items.indexOf(x),1,...x.items.toReversed().map(m=>({...m,allowed:x.allowed})));draw()}
 function join(n){
  const next=items[n+1],both=[items[n],next].flatMap(v=>v.quality?[v]:v.items.toReversed()),allowed=items[n].allowed||next.allowed,old=[items[n],next].find(v=>!v.quality)
  items.splice(n,2,{id:old?.id||Math.max(999,...items.filter(v=>!v.quality).map(v=>v.id))+1,name:old?.name||both.map(partName).join(' / '),allowed,items:both.map(v=>({...v,allowed})).toReversed()});draw()
 }
 function takeOut(x,m){
  if(x.items.length<3)return dissolve(x)
  const best=x.items.at(-1)===m
  x.items.splice(x.items.indexOf(m),1);items.splice(items.indexOf(x)+(best?0:1),0,{...m,allowed:x.allowed});draw()
 }
 const chooseRow=(x,n)=>{
  const row=el('div','','qualityrow'),box=el('input'),name=el('label')
  box.type='checkbox';box.checked=x.allowed;box.onchange=()=>{x.allowed=box.checked;for(const m of x.items)m.allowed=box.checked;draw()}
  name.append(box,block('labels',el('span',partName(x)),...x.quality?[onlyFilms(x)]:x.items.toReversed().map(m=>badge(partName(m)+(data.films.includes(m.quality.id)?' (movies only)':'')))))
  row.append(name,actions(...movers(partName(x),n,items.length,move)));return row
 }
 const groupRow=(x,n)=>{
  const row=el('div','','qualityrow'),next=button('Group with Next',()=>join(n));next.disabled=n===items.length-1
  if(x.quality){row.append(block('labels',el('span',partName(x)),onlyFilms(x)),actions(next,...movers(partName(x),n,items.length,move)));return row}
  const name=el('input'),members=x.items.toReversed(),swap=(from,to)=>{members.splice(to,0,...members.splice(from,1));x.items=members.toReversed();draw()}
  name.type='text';name.value=x.name;name.ariaLabel='Name of the group';name.oninput=()=>{x.name=name.value;keep()};name.onchange=()=>draw()
  row.append(name,actions(next,button('Ungroup',()=>dissolve(x)),...movers(x.name,n,items.length,move)),
   block('members',...members.map((m,k)=>block('member',block('labels',el('span',partName(m)),onlyFilms(m)),actions(button('Take Out',()=>takeOut(x,m)),...movers(partName(m),k,members.length,swap))))))
  return row
 }
 const sizeRow=x=>{
  const row=el('div','','qualityrow sizes'),own=sizes.get(partKey(x))
  row.append(block('labels',el('span',partName(x)),onlyFilms(x)));if(!own)return row
  const hour=raw(el('small',hourly(own)))
  row.append(...own.map((v,n)=>{
   const l=el('label',sizeCaptions[n]),box=el('input');box.type='number';box.min=0;box.max=1000;box.step='any';box.value=v??'';box.placeholder=n?'Unlimited':'0'
   box.oninput=()=>{own[n]=box.value===''?null:Number(box.value);hour.textContent=hourly(own);keep()}
   l.append(box);return l
  }),hour);return row
 }
 const modes={choose:['Qualities','Best quality first. Only ticked qualities are wanted, and those in one group count as equal.'],groups:['Groups','Qualities in one group count as equal, whatever their order.'],sizes:['Sizes','For series only, in MiB per minute of video. The sizes for movies are the same in every profile and stand on the Quality page.']}
 function draw(){
  const cutoff=f.elements.cutoff,allowed=items.filter(x=>x.allowed),old=Number(cutoff.value)||i.cutoff
  // Follow the cutoff into a new group, or out of a split one.
  const kept=allowed.find(x=>partKey(x)===old)||allowed.find(x=>x.items.some(m=>partKey(m)===old)||(split?.id===old&&split.items.some(m=>partKey(m)===partKey(x))))||allowed.at(-1)
  split=null;cutoff.replaceChildren(...allowed.map(x=>new Option(partName(x),partKey(x))));if(kept)cutoff.value=partKey(kept)
  tabs.replaceChildren(...Object.entries(modes).map(([k,[text]])=>{const b=button(text,()=>{mode=k;draw()},k===mode?'selected':'');b.ariaPressed=String(k===mode);return b}))
  hint.textContent=modes[mode][1]
  const rows=mode==='sizes'?items.flatMap(x=>x.quality?[x]:x.items.toReversed()).map(sizeRow):items.map(mode==='groups'?groupRow:chooseRow)
  if(mode==='choose')dragRows(rows,move)
  list.replaceChildren(...rows);keep()
 }
 draw()
 const end=f.lastElementChild
 if(!scored)f.insertBefore(block('formatnote',el('p','Custom formats give releases a score. There are none yet.'),actions(button('Custom Formats',()=>go('Custom Formats')))),end)
 for(const n of [order,el('h3','Qualities'),tabs,hint,list])f.insertBefore(n,end)
 const upgrading=d=>d.upgrades==='1',some=(name,v)=>scored||Number(i[name])!==v
 showWhen(f,{cutoff:upgrading,score:()=>some('minFormatScore',0),until:d=>upgrading(d)&&some('cutoffFormatScore',0),step:d=>upgrading(d)&&some('minUpgradeFormatScore',1)})
 popup((id?'Edit':'Add')+' Quality Profile',asking(f));widen()
}

const waitText=n=>n?n+(n===1?' Minute':' Minutes'):'No Delay'
const waitKinds={'both-usenet':'Prefer Usenet','both-torrent':'Prefer Torrent','only-usenet':'Only Usenet','only-torrent':'Only Torrent'}
const waitKind=r=>r.protocols==='both'?r.preferred==='torrent'?'both-torrent':'both-usenet':'only-'+r.protocols
function delayEditor(r={protocols:'both',preferred:'usenet'},tags=[]){
 const kind=waitKind(r),first=r.id===1
 const f=form([...first?[]:[['tag','Tags, separated by commas',r.tag,'text',true,{help:'Counts for titles with at least one of these tags'}]],
  ['protocol','Preferred Protocol',kind,Object.entries(waitKinds),false,{help:'Which protocol is used, and which comes first among equal releases'}],
  ['usenet_delay','Usenet Delay',r.usenet_delay||0,'number',true,{min:0,help:'Minutes to wait before a release from Usenet is grabbed'}],
  ['torrent_delay','Torrent Delay',r.torrent_delay||0,'number',true,{min:0,help:'Minutes to wait before a torrent is grabbed'}],
  ['skip_best','Bypass if Highest Quality',r.skip_best?1:0,addYes,false,{help:'Does not wait for a release of the preferred protocol in the highest quality of the profile'}],
  ['skip_score','Bypass if Above Custom Format Score',r.skip_score?1:0,addYes,false,{help:'Does not wait for a release of the preferred protocol whose score is high enough'}],
  ['enough_score','Minimum Custom Format Score',r.enough_score||0,'number',true,{help:'The score from which the delay is bypassed'}],
  ['Further limits'],
  ['minimum','Minimum Size (MB)',r.minimum||0,'number',true,{min:0,help:'Smaller releases are refused. Zero means no limit.'}],
  ['seeders','Minimum Seeders',r.seeders||0,'number',true,{min:0,help:'Torrents with fewer are refused. Zero means no limit.'}],
  ['score','Lowest Accepted Score',r.score||0,'number',true,{help:'Releases with a lower custom format score are refused'}]],'Save',({protocol,...d})=>{
   const [use,which]=protocol.split('-')
   return change('restriction',{...d,...(protocol===kind?{protocols:r.protocols,preferred:r.preferred}:{protocols:use==='both'?'both':which,preferred:which}),...(r.id?{id:r.id}:{})})
  })
 if(!first)suggestTags(f.elements.tag,tags)
 showWhen(f,{usenet_delay:d=>d.protocol!=='only-torrent',torrent_delay:d=>d.protocol!=='only-usenet',enough_score:d=>d.skip_score==='1'})
 popup((r.id?'Edit':'Add')+' Delay Profile',first?el('p','This is the default profile. It counts for all titles that no other delay profile is for.'):'',asking(f))
}
function releaseEditor(r={},sources=[],tags=[]){
 const f=form([['title','Name',r.title],['enabled','Enable Profile',r.enabled??1,addYes],
  'Patterns',
  ['required','Must Contain',r.required,'text',false,{help:'Separated by commas. A release needs at least one of these terms, in upper or lower case. Write /expression/i for a regular expression.'}],
  ['excluded','Must Not Contain',r.excluded,'text',false,{help:'A release with any of these terms is refused'}],
  ['preferred','Preferred Terms',r.preferred,'text',false,{help:'Releases with these terms come first'}],
  ['limit_mb','Maximum Size (MB)',r.limit_mb||0,'number',true,{min:0,help:'Larger releases are refused. Zero means no limit.'}],
  ['aired','Reject Unaired Releases',r.aired||0,addYes,false,{help:'Series only. Refuses releases from before their episodes aired.'}],
  ['grace','Air Date Grace Period',r.grace||0,'number',true,{help:'Hours before (negative) or after the air date from which releases are accepted'}],
  ['early','Allow Season Pack Before All Episodes Have Aired',r.early||0,addYes,false,{help:'Series only. Takes a season although some of its episodes are still to come.',warn:'Such a pack can lack episodes or hold false ones.'}],
  'Scope',
  ['indexers','Indexers',r.indexers||[],{many:sources.map(s=>[s.id,s.title])},false,{help:'With none selected, the profile counts for all of them',warn:'Releases of the other indexers are not checked by this profile, so an unwanted one may still be grabbed.'}],
  ['tag','Tags',r.tag,'text',false,{help:'Separated by commas. Without tags, the profile counts for all titles.'}],
  ['without','Excluded Tags',r.without,'text',false,{help:'Separated by commas. The profile does not count for titles with one of these tags.'}]],'Save',d=>change('rule',r.id?{...d,id:r.id}:d))
 suggestTags(f.elements.tag,tags);suggestTags(f.elements.without,tags);showWhen(f,{grace:d=>d.aired==='1'})
 popup((r.id?'Edit':'Add')+' Release Profile',asking(f))
}
function languageEditor(data,i={}){
 const f=form([['name','Name',i.name,'text',true],['languages','Languages',i.languages?i.languages.filter(x=>x.allowed).map(x=>x.language.id):[1],{many:data.languages.map(l=>[l.id,l.name])},true,{help:'Releases in any of these are accepted. Unknown stands for releases that name no language.'}],['cutoff','Preferred Language',i.cutoff?.id??1,data.languages.map(l=>[l.id,l.name])]],'Save',d=>
  change('save-profile',{kind:'languageprofile',id:i.id||'',body:JSON.stringify({name:d.name,cutoff:{id:Number(d.cutoff)},languages:d.languages.split(',').filter(Boolean).map(id=>({language:{id:Number(id)},allowed:true}))})}))
 popup((i.id?'Edit':'Add')+' Language Profile',asking(f))
}
function languageAssignment(data,tags,i={}){
 const f=form([['tag','Tags',i.tag,'text',false,{help:'Separated by commas. Without tags, this is the default.'}],['profile','Language Profile',i.profile||data.profiles[0]?.id,data.profiles.map(r=>[r.id,r.name]),true]],'Apply',d=>change('assign-language',d))
 suggestTags(f.elements.tag,tags);popup('Assign Language Profile',asking(f))
}
async function profilesPage(gen){
 const [data,delays,rules,sources,languages,known,o]=await Promise.all([api('quality'),api('restrictions'),api('rules'),api('providers'),api('language-profiles'),callApp('movie','GET','tag'),api('options')]);if(gen!==seq)return
 settingsTools()
 const tags=known.map(t=>t.label),part=(title,text)=>$('results').append(el('h2',title),el('p',text)),cards=all=>{if(all.length){const box=el('div','','cards');box.append(...all);$('results').append(box)}}
 $('panel').append(el('h1','Profiles'))
 part('Quality Profiles','Which qualities a title may have, and until when better files are fetched.')
 cards(data.profiles.map(i=>{
  const key=i.cutoff,cutoff=i.items.find(x=>partKey(x)===key),remove=button('Remove',()=>leave('quality profile',i.name,'delete-quality',{id:i.id}))
  if(i.id===1080||data.used.includes(i.id)){remove.disabled=true;remove.title=i.id===1080?'Titles found on disk get this profile, so it stays':'Titles, lists or settings use this profile'}
  return block('card',block('cardhead',raw(link(i.name,()=>qualityProfileEditor(data,i))),badge(i.upgradeAllowed?'Upgrades allowed':'No upgrades',i.upgradeAllowed?'good':'')),
   block('labels',...i.items.filter(x=>x.allowed).toReversed().map(x=>{const b=badge(partName(x),i.upgradeAllowed&&x===cutoff?'blue':'');if(!x.quality)b.title=x.items.toReversed().map(partName).join(', ');return b})),
   i.upgradeAllowed&&cutoff?el('small','Upgrade until '+partName(cutoff)):'',
   actions(button('Edit',()=>qualityProfileEditor(data,i)),button('Clone',()=>qualityProfileEditor(data,i,true)),remove))
 }))
 $('results').append(actions(button('Add Quality Profile',()=>qualityProfileEditor(data),'primary')))

 part('Delay Profiles','How long to wait for a better release after the first one was published. The first profile in this order that shares a tag with a title counts.')
 const own=delays.filter(r=>r.id!==1),limited=delays.some(r=>r.minimum||r.seeders||r.score),place=async(from,to)=>{
  const order=own.map(r=>r.id),[id]=order.splice(from,1);order.splice(to,0,id)
  await callApp('movie','PUT','delayprofile/reorder/'+id,{query:{after:order[to-1]||0}});await render()
 }
 const lists=table(['Preferred Protocol','Usenet Delay','Torrent Delay',...limited?['Further Limits']:[],'Tags','Actions'],[...own,...delays.filter(r=>r.id===1)],r=>[
  waitKinds[waitKind(r)],r.protocols==='torrent'?'-':waitText(r.usenet_delay),r.protocols==='usenet'?'-':waitText(r.torrent_delay),
  ...limited?[[r.minimum&&'From '+r.minimum+' MB',r.seeders&&'From '+r.seeders+' seeders',r.score&&'From score '+r.score].filter(Boolean).join(', ')||'—']:[],
  r.id===1?badge('Default'):raw(el('span',r.tag)),
  actions(...r.id===1?[]:movers('the profile for '+r.tag,own.indexOf(r),own.length,place),button('Edit',()=>delayEditor(r,tags)),r.id===1?'':button('Remove',()=>leave('delay profile for the tag',r.tag,'remove-restriction',{id:r.id})))])
 dragRows([...lists.querySelectorAll('tbody tr')].slice(0,own.length),place)
 $('results').append(actions(button('Add Delay Profile',()=>delayEditor(undefined,tags),'primary')))

 part('Release Profiles','Which words a release must or must not have. Every profile that fits a title counts.')
 const site=id=>sources.find(s=>s.id===id)?.title||'Indexer '+id
 cards(rules.map(r=>block('card',block('cardhead',raw(link(r.title||'Unnamed',()=>releaseEditor(r,sources,tags))),badge(r.enabled?'Enabled':'Disabled',r.enabled?'good':'')),
  block('facts',...[['Must contain',r.required],['Must not contain',r.excluded],['Preferred',r.preferred],['At most',r.limit_mb&&r.limit_mb+' MB'],['Air date',r.aired&&'Unaired releases are refused'],['Season packs',r.early&&'Before all episodes aired'],['Indexers',r.indexers.map(site).join(', ')],['Tags',r.tag],['Not for tags',r.without]].filter(x=>x[1]).map(([name,text])=>block('fact',el('small',name),raw(el('span',text))))),
  actions(button('Edit',()=>releaseEditor(r,sources,tags)),button('Remove',()=>leave('release profile',r.title||'Unnamed','unrule',{id:r.id}))))))
 $('results').append(actions(button('Add Release Profile',()=>releaseEditor(undefined,sources,tags),'primary')))

 part('Language Profiles','Which languages the releases of a title may have, by tag. The language is read from the name of the release.')
 if(languages.profiles.length)table(['Name','Languages','Preferred Language','Actions'],languages.profiles,i=>[raw(el('span',i.name)),i.languages.filter(l=>l.allowed).map(l=>l.language.name).join(', '),i.cutoff.name,actions(button('Edit',()=>languageEditor(languages,i)),button('Remove',()=>leave('language profile',i.name,'delete-profile',{kind:'languageprofile',id:i.id})))])
 if(languages.assignments.length)table(['Tags','Language Profile','Actions'],languages.assignments,i=>[i.tag?raw(el('span',i.tag)):badge('Default'),raw(el('span',i.name)),actions(button('Edit',()=>languageAssignment(languages,tags,i)),button('Remove',()=>leave('language profile assignment for',i.tag||'Default','assign-language',{tag:i.tag,profile:0})))])
 $('results').append(actions(button('Add Language Profile',()=>languageEditor(languages),'primary'),languages.profiles.length?button('Assign Language Profile',()=>languageAssignment(languages,tags)):''))

 part('Audio','Whether you want films and series dubbed, in their original language with subtitles, or with several audio languages. Prefer puts matching releases and files first among those of equal quality. Force refuses releases whose name does not promise it, and a file without it waits until you import it with Manual Import.')
 const sounds=[['','Any'],['dub','Dub (home language)'],['sub','Sub (original language)'],['dual','Dual (original and home language)'],['multi','Multi (both and at least one more)']],strength=[['prefer','Prefer'],['force','Force']]
 $('results').append(settingsForm('audio',[['home_language','Home Language',o.home_language,languages.languages.filter(l=>l.id>0&&l.id!==31).map(l=>[l.id,l.name]),true,{help:'The language of a dub. A title that was made in it only needs that one.'}],
  ['audio_anime','Audio of Anime',o.audio_anime,sounds,false,{help:'Series of the type Anime, and animated Japanese films. The names of most releases only mention a dub or several languages, so others count as original.'}],['audio_anime_rule','For Anime',o.audio_anime_rule,strength],
  ['audio_other','Audio of Other Films and Series',o.audio_other,sounds,false,{help:'The language in the quality profile and Language Profiles still count. Subtitles are not checked.'}],['audio_other_rule','For Other Films and Series',o.audio_other_rule,strength]],d=>api('configure',d)))
}

// Settings → Quality: what the qualities are called, how large films may be, and the way back to the usual values.
const sizeCaptions=['Minimum','Preferred','Maximum']
function checkSizes(name,[min,preferred,max]){
 const over=(a,b)=>a!=null&&b!=null&&a>b
 if(over(min,preferred)||over(preferred,max)||over(min,max))throw Error(name+': the sizes must go up from minimum to preferred to maximum.')
}
const sizeOf=v=>v===''?null:Number(v)
async function qualityPage(gen){
 const [films,series]=await Promise.all(['movie','series'].map(kind=>callApp(kind,'GET','qualitydefinition')));if(gen!==seq)return
 settingsTools();tool('Refresh','Reset Definitions',resetDefinitions)
 $('panel').append(el('h1','Quality'),el('p','The titles are used in names of files.'))
 const part=(kind,title,text,list)=>{
  const film=kind==='movie',rows=list.toReversed()
  const f=settingsForm('quality-'+kind,rows.flatMap(x=>[['title-'+x.id,'Title',x.title],...film?sizeNames.map((k,n)=>[k+'-'+x.id,sizeCaptions[n],x[k]??'','number',false,{min:0,max:2000,step:'any'}]):[]]),async d=>{
   const body=rows.map(x=>film?{id:x.id,title:d['title-'+x.id],...Object.fromEntries(sizeNames.map(k=>[k,sizeOf(d[k+'-'+x.id])]))}:{id:x.id,title:d['title-'+x.id]}).filter((now,n)=>Object.keys(now).some(k=>(now[k]??null)!==(rows[n][k]??null)))
   if(film)for(const x of body)checkSizes(rows.find(r=>r.id===x.id).quality.name,sizeNames.map(k=>x[k]))
   if(body.length)await callApp(kind,'PUT','qualitydefinition/update',{body})
  })
  f.replaceChildren(...rows.map(x=>{
   const title=f.elements['title-'+x.id],boxes=film?sizeNames.map(k=>f.elements[k+'-'+x.id]):[],hour=raw(el('small')),tell=()=>{hour.textContent=hourly(boxes.map(b=>sizeOf(b.value)))}
   title.ariaLabel='Title of '+x.quality.name;title.maxLength=150
   boxes.forEach((box,n)=>{box.placeholder=n?'Unlimited':'0';box.addEventListener('input',tell)})
   const row=block('qualityrow sizes',block('labels',el('span',x.quality.name)),...[title,...boxes].map(b=>b.closest('label')))
   if(film){tell();row.append(hour)}else row.append(actions(button('Set for Every Profile',()=>sharedSizes(x))))
   return row
  }))
  f.classList.add('qualityorder');$('panel').append(el('h2',title),el('p',text),f)
 }
 part('movie','Movies','Sizes in MiB per minute of video. They follow the running time of the movie, and an empty field means no limit.',films)
 part('series','Series','The sizes for series are part of each quality profile: Settings → Profiles.',series)
}
async function sharedSizes(x){
 const now=(await api('quality-limits',{id:0})).find(r=>r.id===x.id)||{}
 popup('Sizes of '+x.quality.name,el('p','For series, in MiB per minute of video. This replaces the sizes of this quality in every quality profile. An empty field means no limit.'),
  asking(form(sizeNames.map((k,n)=>[k,sizeCaptions[n],now[k]??'','number',false,{min:0,max:1000,step:'any'}]),'Save',d=>{
   const own=sizeNames.map(k=>sizeOf(d[k]));checkSizes(x.quality.name,own)
   return change('quality-limit',{kind:'series',id:x.id,body:JSON.stringify({title:x.title,...Object.fromEntries(sizeNames.map((k,n)=>[k,own[n]]))})})
  })))
}
function resetDefinitions(){
 popup('Reset Quality Definitions',el('p','Movies get the sizes that Radarr begins with. Those of series are in the quality profiles and stay.'),form([['kind','For','both',[['both','Movies and series'],['movie','Movies'],['series','Series']]],['titles','Reset Titles',0,addYes,false,{help:'The titles of the qualities go back to their usual names as well'}]],'Reset',async d=>{
  // What was typed and not saved would otherwise come back.
  pageForms.length=0;drafts={}
  for(const kind of d.kind==='both'?['movie','series']:[d.kind])await runTask(kind,{name:'ResetQualityDefinitions',resetTitles:d.titles==='1'})
  await finished('Quality definitions reset')
 }))
}
