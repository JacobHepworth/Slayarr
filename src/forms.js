// Forms: help below a field, fields for advanced use, one Save Changes for all forms of a page, and a question
// before changes are lost.
function setAdvanced(on){
 localStorage.advanced=String(on);showAdvanced()
}
function showAdvanced(){
 const on=localStorage.advanced==='true';document.body.classList.toggle('advanced',on)
 for(const b of document.querySelectorAll('.advancedswitch')){b.lastChild.textContent=on?'Hide Advanced':'Show Advanced';b.title=on?'Shown, click to hide':'Hidden, click to show';b.ariaPressed=String(on)}
}
function advancedButton(glyph=''){
 const on=localStorage.advanced==='true',b=button(on?'Hide Advanced':'Show Advanced',()=>setAdvanced(localStorage.advanced!=='true'),'advancedswitch',glyph)
 b.ariaPressed=String(on);return b
}
// Puts the help of a field below it. An advanced one only shows after Show Advanced.
function explain(label,{help,warn,link,advanced}={}){
 if(help)label.append(el('small',help))
 if(warn)label.append(el('small',warn,'warn'))
 if(link){const a=el('a','More information');a.href=link;a.target='_blank';a.rel='noopener noreferrer';const s=el('small');s.append(a);label.append(s)}
 if(advanced)label.classList.add('extra')
 return label
}
const holds=f=>Object.fromEntries([...f.elements].filter(x=>x.name).map(x=>[x.name,x.type==='checkbox'?x.checked:x.multiple?[...x.selectedOptions].map(o=>o.value).join():x.value]))
const differs=(f,kept)=>Object.entries(holds(f)).filter(([k,v])=>v!==kept[k])
// The forms of the page in front. What was typed in them outlives drawing the page again.
const pageForms=[]
let drafts={},saver,saving=false,address=''
const changedForms=()=>pageForms.filter(p=>differs(p.form,p.kept).length)
const unsaved=()=>changedForms().length>0||Object.keys(drafts).some(k=>!pageForms.some(p=>p.key===k))
function keepDrafts(){
 for(const p of pageForms){const now=differs(p.form,p.kept);if(now.length)drafts[p.key]=now;else delete drafts[p.key]}
 pageForms.length=0;saver=undefined
}
function showUnsaved(){
 if(!saver)return
 const some=changedForms().length>0
 saver.disabled=saving||!some;saver.lastChild.textContent=saver.title=some?'Save Changes':'No Changes'
}
function settingsTools(){
 $('tools').append(advancedButton('Settings'))
 saver=button('No Changes',()=>{},'','Save');saver.onclick=()=>run(()=>saveSettings());saver.disabled=true;$('tools').append(saver)
}
// A form of a settings page. `save` gets its values, and says false when the person changed their mind.
function settingsForm(key,fields,save){
 const f=form(fields,'',()=>saveSettings(part)),part={key,form:f,save,kept:holds(f)}
 for(const x of f.querySelectorAll('input[type=password]'))x.autocomplete='new-password'
 for(const [name,v] of drafts[key]||[]){
  const x=f.elements[name];if(!x)continue
  if(x.type==='checkbox')x.checked=v;else if(x.multiple)for(const o of x.options)o.selected=v.split(',').includes(o.value);else x.value=v
 }
 delete drafts[key];pageForms.push(part)
 for(const type of ['input','change'])f.addEventListener(type,showUnsaved)
 showUnsaved();return f
}
// Saves the forms that changed, and `extra` in any case.
async function saveSettings(extra){
 const parts=pageForms.filter(p=>p===extra||differs(p.form,p.kept).length)
 if(saving||!parts.length||!parts.every(p=>p.form.reportValidity()))return
 saving=true;showUnsaved()
 try{
  for(const p of parts){const now=holds(p.form);if(await p.save(p.form.read())===false)return;p.kept=now}
  await render();note('Settings saved')
 }finally{saving=false;showUnsaved()}
}
// A window that asks before it closes with changes in it.
function asking(f){f.kept=holds(f);return f}
const changedWindow=()=>$('modal').open&&[...$('content').querySelectorAll('form')].some(f=>f.kept&&differs(f,f.kept).length)
const giveUp=()=>confirm('You have unsaved changes. Leave without saving them?')
const mayClose=()=>!changedWindow()||giveUp()
function mayLeave(){
 if((unsaved()||changedWindow())&&!giveUp())return false
 pageForms.length=0;drafts={};saver=undefined;for(const f of $('content').querySelectorAll('form'))delete f.kept
 return true
}
// The one button that finishes a window.
function mainButton(){const all=[...$('content').querySelectorAll('.primary')].filter(b=>b.offsetParent);return all.length===1&&!all[0].disabled?all[0]:null}
function startForms(){
 const modal=$('modal');modal.tabIndex=-1;modal.setAttribute('aria-labelledby','dialogTitle')
 $('close').onclick=()=>{if(mayClose())modal.close()}
 modal.addEventListener('cancel',e=>{if(e.target===modal&&!mayClose())e.preventDefault()})
 for(const a of document.querySelectorAll('header a'))a.onclick=e=>{if(!e.ctrlKey&&!e.metaKey&&!e.shiftKey&&!mayLeave())e.preventDefault()}
 window.onpopstate=()=>{if(mayLeave())route();else history.pushState(null,'',address)}
 window.addEventListener('beforeunload',e=>{if(unsaved()||changedWindow())e.preventDefault()})
 document.addEventListener('keydown',e=>{
  if(e.repeat||e.altKey||e.shiftKey||e.defaultPrevented)return
  if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='s'){
   if(modal.open){const b=mainButton();if(b?.form){e.preventDefault();b.click()}}
   else if(pageForms.length){e.preventDefault();run(()=>saveSettings())}
  }
  else if(e.key==='Enter'&&!e.ctrlKey&&!e.metaKey&&modal.open&&!e.target.closest?.('input,select,textarea,button,a,summary,[contenteditable]')){const b=mainButton();if(b){e.preventDefault();b.click()}}
 })
}
// What the settings are for. The third value marks a setting for advanced use: one that both originals keep back,
// or the only one that has it.
const settingHelp={
 ui:{uiLanguage:['The language of this page'],enableColorImpairedMode:['Makes states easier to tell apart without relying on colour']},
 look:{showRelativeDates:['Dates close to now are named, such as Today'],movieInfoLanguage:['Used the next time a movie is refreshed']},
 metadata:{preferredMetadataLanguage:['For new series and those without a language of their own. Used the next time a series is refreshed']},
 host:{
  wireguardConfig:['Paste a WireGuard configuration with [Interface] and [Peer]'],
  wireguardKillSwitch:['Blocks proxied requests and DNS if the WireGuard tunnel is down instead of falling back to a direct connection'],
  proxyUsername:['Only if the proxy asks for a user name'],proxyPassword:['Only if the proxy asks for a password'],
  proxyBypassFilter:['Start a name with *. to include its subdomains'],
  certificateValidation:['How strictly certificates of other services are checked. Only relax this if you know the risk.'],
  instanceName:['Shown in the title of the browser tab and in logs'],
  applicationUrl:['The full address, with https:// and any port and path',,1],
  urlBase:['Only needed behind a reverse proxy','Restart Slayarr for this to take effect']},
 ratings:{certificationCountry:['Used the next time a title is refreshed']},
 indexer:{
  minimumAge:['Usenet only. Gives a new release time to reach your provider before it is grabbed.'],
  retention:['Usenet only. Releases older than this are refused. Zero means no limit.'],
  maximumSize:['Releases larger than this are refused. Zero means no limit.'],
  availabilityDelay:['Movies only. Days before (negative) or after the release date at which a search begins.'],
  rssSyncInterval:['How often all indexers are asked for new releases','Each indexer has rules about how often it may be asked. Follow them.',1],
  allowHardcodedSubs:['Movies only. Otherwise these releases are refused.',,1],
  whitelistedHardcodedSubs:['Movies only. Releases with these words are not refused for their subtitles.',,1],
  preferIndexerFlags:['Movies only. Among equal releases, one with a flag such as freeleech comes first.']},
 mediamanagement:{
  minimumFreeSpaceWhenImporting:['Files are not imported if less than this would remain'],
  skipFreeSpaceCheckWhenImporting:['Helps when the free space of a root folder cannot be read',,1],
  skipFreeSpaceCheckWhenGrabbing:['Series only. The size that a release claims is otherwise compared with the free space.',,1],
  episodeTitleRequired:['Series only. An episode still called TBA waits up to 48 hours if its title is part of the file name.'],
  seasonPackUpgrade:['Series only. How many episodes must get a better file before a season pack is grabbed.'],
  seasonPackUpgradeThreshold:['Series only. Used when a share of the episodes is enough.'],
  copyUsingHardlinks:['A torrent can go on seeding without using the space twice. The download and the library must be on the same volume.','A locked file can prevent renaming while it is being seeded.'],
  useScriptImport:['Your own script then copies the files, for instance to convert them',,1],scriptImportPath:['The full path of the script',,1],
  createEmptySeriesFolders:['Made while the library is scanned'],
  deleteEmptyFolders:['Done while the library is scanned and when files are deleted'],
  fileDate:['Set when a file is imported or scanned'],
  downloadPropersAndRepacks:['Whether a proper or repack of the same quality replaces a file. With Do not Prefer, custom formats decide.'],
  rescanAfterRefresh:['Looks for changed files after the details of a title were refreshed','Unless this is set to Always, changes to files are not noticed by themselves.',1],
  setPermissionsLinux:['Applied when files are imported or renamed','Leave this off if you are unsure what it does.',1],
  chmodFolder:['An octal number for folders. Files get the same without the right to execute.','Only works if Slayarr owns the files. It is better to let the download client set them.',1],
  chownGroup:['Use the number for network drives','Only works if Slayarr owns the files. It is better to let the download client use the same group.',1],
  recycleBinCleanupDays:['Older files in the recycle bin are deleted for good. Zero keeps them.'],
  importExtraFiles:['Such as subtitles and .nfo files that lie beside a video'],
  extraFileExtensions:['Separated by commas. For example: srt, nfo. A .nfo file is kept as .nfo-orig.'],
  userRejectedExtensions:['Separated by commas, such as ext, xyz. Downloads with such a file fail if the indexer is set to fail them'],
  enableMediaInfo:['Parts of each file are read for this, which can keep the drive or network busy during a scan',,1],
  autoUnmonitorPreviouslyDownloadedEpisodes:['Series only. For files that disappeared from the drive.']},
 movies:{
  createEmptyMovieFolders:['Made while the library is scanned',,1],fileDate:['Set when a file is imported or scanned',,1],
  autoUnmonitorPreviouslyDownloadedMovies:['For files that disappeared from the drive']},
 downloadclient:{
  enableCompletedDownloadHandling:['Finished downloads go to the library by themselves',,1],
  autoRedownloadFailed:['Looks for another release and grabs it'],
  autoRedownloadFailedFromInteractiveSearch:['Also when you had chosen the failed release yourself'],
  downloadClientWorkingFolders:['Nothing is imported from folders whose name begins with one of these',,1]},
 filmclients:{checkForFinishedDownloadInterval:['How often the download clients are asked how far they are',,1]},
 movienaming:{
  renameMovies:['Otherwise files keep the name they came with'],replaceIllegalCharacters:['Characters that a file name cannot have are otherwise left out'],
  colonReplacementFormat:['What stands in place of a colon. Smart Replace uses a dash or a space and a dash, as it fits the name.'],movieFolderFormat:['Used when a movie is added or moved','Leave out what belongs to a file, such as its quality. Radarr will not support that in future.',1]},
 naming:{
  renameEpisodes:['Otherwise files keep the name they came with'],replaceIllegalCharacters:['Characters that a file name cannot have are otherwise left out'],
  colonReplacementFormat:['What stands in place of a colon. Smart Replace uses a dash or a space and a dash, as it fits the name.'],customColonReplacementFormat:['These characters stand in place of a colon'],
  seriesFolderFormat:['Used when a series is added or moved']}
}
const helpFor=(section,key)=>{const [help,warn,advanced]=settingHelp[section]?.[key]||[];return {help,warn,advanced:!!advanced}}
