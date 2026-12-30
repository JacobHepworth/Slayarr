// Settings itself, General and UI.
const settingsPages=[['Media Management','Names of files and folders, imports, root folders and permissions'],['Profiles','Quality, language, delay and release profiles'],['Quality','Names and sizes of the qualities'],['Custom Formats','Conditions that give releases a score'],['Indexers','Where releases are searched, and the rules for all of them'],
 ['Download Clients','The programs that download, what happens afterwards, and path mappings'],['Import Lists','Titles that come to the library by themselves, and those that never do'],['Connect','Messages, media servers and scripts of your own'],['Metadata','Files with details and pictures for media players'],['Metadata Source','TMDB, its key and language, and scene numbers'],
 ['Tags','Every tag with what uses it, and rules that add tags'],['General','Address, API key, proxy, log and updates'],['UI','Themes, calendar, dates and languages']]
function settingsHome(){
 const grid=el('div','','cards');grid.append(...settingsPages.map(([name,text])=>block('card',block('cardhead',link(name,()=>go(name))),block('cardbody',el('small',text)))))
 $('panel').append(el('h1','Settings'),grid)
}
const logLevels=[['','Default'],['off','Off'],['fatal','Fatal'],['error','Error'],['warn','Warn'],['info','Info'],['debug','Debug'],['trace','Trace']]
async function generateKey(had){
 if(had&&!confirm('Replace the API key? Apps with the old key lose their access until you give them the new one, and changes through the API are switched off again.'))return
 const key=[...crypto.getRandomValues(new Uint8Array(16))].map(n=>n.toString(16).padStart(2,'0')).join(''),x=el('input')
 await api('configure',{api_key:key});await render()
 x.value=key;x.readOnly=true;x.ariaLabel='API key';x.onfocus=()=>x.select()
 popup('New API Key',el('p','Copy the key now. It is not shown again.'),raw(x),actions(button('Copy',()=>copyText(key,'the API key'),'primary'),button('Close',()=>$('modal').close())))
}
async function generalPage(gen){
 const [o,p]=await Promise.all([api('options'),api('preferences')]);if(gen!==seq)return
 const configure=d=>api('configure',d),host={host:p.host},x=(key,label,type,more)=>['host',key,label,type,more],proxied={when:d=>d.proxyEnabled==='1'},classic={when:d=>d.proxyEnabled==='1'&&d.proxyType!=='wireguard'},wg={when:d=>d.proxyEnabled==='1'&&d.proxyType==='wireguard'}
 settingsTools();$('panel').append(el('h1','General'))
 settingGroup('Host',host,[x('urlBase','URL Base','text'),x('instanceName','Instance Name','text'),x('applicationUrl','Application URL','text')],{caption:'The container decides the port and the address that Slayarr listens on.'})
 $('panel').append(el('h3','Security'),el('p',o.protected?'Everyone signs in with an account.':'Nobody has an account yet, so everyone who uses this computer can open Slayarr.'),actions(o.protected?button('Users',()=>go('Users')):button('Create account',()=>firstAccount({first:{}})),button('Media Server',()=>go('Media Server'))))
 $('panel').append(el('p',o.api_key?'An API key is set. Only its owner can see it, so a lost one has to be replaced.':'Without an API key, no app can use the API.'),
  el('p','Apps send the key as X-Api-Key to '+['radarr','sonarr','prowlarr'].map(a=>location.origin+BASE+'/'+a).join(', ')+'.'),
  actions(button('Generate API Key',()=>generateKey(o.api_key)),o.api_key?button('Turn off the API',()=>{if(confirm('Turn off the API? Apps such as Seerr lose their access until you set a key again.'))return change('configure',{api_key:''})}):''),
  settingsForm('api_key',[['api_key','API key of your own','','password',true,{help:'At least 16 characters. Replaces the current key and switches off changes through the API.'}]],configure))
 if(o.api_key)$('panel').append(settingsForm('api_write',[['api_write','Allow changes through the API',Number(!!o.api_write),addYes,false,{help:'Lets apps manage settings, tags, lists and monitoring, add and remove titles, recycle videos, send releases and run tasks'}]],configure))
 settingGroup('Certificates',host,[x('certificateValidation','Certificate Validation',[['enabled','Enabled'],['disabledForLocalAddresses','Disabled for Local Addresses'],['disabled','Disabled']])])
 settingGroup('Proxy',host,[x('proxyEnabled','Use Proxy'),x('proxyType','Proxy Type',[['http','HTTP(S)'],['socks4','Socks4'],['socks5','Socks5 (Support TOR)'],['wireguard','WireGuard']],proxied),x('wireguardConfig','WireGuard Configuration','textarea',wg),x('wireguardKillSwitch','Kill Switch','',wg),x('proxyHostname','Hostname','text',classic),x('proxyPort','Port','number',{...classic,min:1,max:65535}),x('proxyUsername','Username','text',classic),x('proxyPassword','Password','password',classic),x('proxyBypassFilter','Ignored Addresses','text',proxied),x('proxyBypassLocalAddresses','Bypass Proxy for Local Addresses','',proxied)],{caption:'For requests to other services.'})
 settingGroup('Logging',host,[x('consoleLogLevel','Console Log Level',logLevels)])
 settingGroup('Updates',host,[x('branch','Branch',[...new Set(['main','master','develop','nightly',p.host.branch])])])
 $('panel').append(el('h3','Backups'),el('p','How often backups are made, and how long they are kept, is set under System → Backup.'),actions(button('Backup',()=>go('Backup'))))
}
const shortDates=['MMM D YYYY','DD MMM YYYY','MM/D/YYYY','MM/DD/YYYY','DD/MM/YYYY','YYYY-MM-DD'],longDates=['dddd, MMMM D YYYY','dddd, D MMMM YYYY']
async function uiPage(gen){
 const p=await api('preferences');if(gen!==seq)return
 prefs=p;nav()
 const sources={ui:p.ui,look:p.look,seriesui:p.seriesui},dated=all=>all.map(f=>[f,formatDate(new Date(),f)]),spoken=p.languages.filter(l=>l.id).map(l=>[l.id,l.name])
 settingsTools();$('panel').append(el('h1','UI'),el('h3','Theme'),themePicker())
 settingGroup('Style',sources,[['seriesui','headerColor','Header Color',[['fullColor','Full Color'],['gradient','Gradient']]],['ui','enableColorImpairedMode','Enable Color-Impaired Mode']])
 settingGroup('Calendar',sources,[['ui','firstDayOfWeek','First Day of Week',Array.from({length:7},(_,n)=>[n,new Date(2024,0,n+7).toLocaleDateString(p.locale,{weekday:'long'})])],['look','calendarWeekColumnHeader','Week Column Header',dated(weekHeaders)]])
 settingGroup('Movies',sources,[['look','movieRuntimeFormat','Runtime Format',[['hoursMinutes','1h 15m'],['minutes','75 min']]]])
 settingGroup('Dates',sources,[['seriesui','timeZone','Time Zone',[['','As on this device'],...Intl.supportedValuesOf('timeZone').map(z=>[z,z.replaceAll('_',' ')])]],['look','shortDateFormat','Short Date Format',dated(shortDates)],['look','longDateFormat','Long Date Format',dated(longDates)],
  ['look','timeFormat','Time Format',[['h(:mm)a','5pm / 5:30pm'],['HH:mm','17:00 / 17:30']]],['look','showRelativeDates','Show Relative Dates']])
 settingGroup('Language',sources,[['look','movieInfoLanguage','Movie Info Language',[[-2,'Original'],...spoken]],['ui','uiLanguage','UI Language',p.locales.map(l=>[l.value,l.name])]],{caption:'Log entries and some messages from the server remain in English.'})
}
