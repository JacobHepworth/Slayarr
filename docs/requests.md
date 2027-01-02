# Requests

People in your household can ask for films and series without reaching anything else in Slayarr. This does the part of Seerr or Ombi. There are three ways to use it.

| Way | For |
| --- | --- |
| [The request page](#the-request-page) | Everybody with a browser. Nothing to install |
| [The plugin](#the-plugin-for-jellyfin-and-ferrofin) | A **Requests** tab inside Jellyfin or Ferrofin |
| [Seerr](#with-seerr) | Those who already use Seerr and want to keep it |

![The request page](images/portal.jpg)

## Compared with Seerr and Ombi

| | Slayarr |
| --- | --- |
| Ask for films, and for single seasons | Yes, with a note |
| Approve, decline and reply | Yes. Trusted people can skip the wait |
| Limits for each person | Movies and seasons in a number of days, and lookups at TMDB in an hour |
| Report a broken file, or ask for better quality | Yes. A replacement can be started from the request |
| Accounts | Slayarr's own, or from Jellyfin, Ferrofin or Plex. One account can be linked with both servers |
| Follow a download | Progress, time left and release days |
| Notifications | The administrator hears through the services under Connect. People see news on the page |
| Several Radarr or Sonarr servers | No. Requests go to this Slayarr |

Requests are tested as a whole with stand-ins for TMDB, indexers and media servers. Sign-in was checked against real Jellyfin and Ferrofin servers, but Plex has only met a stand-in.

## The request page

1. Add your TMDB key under **Settings → Metadata Source**.
2. Add people under **Requests → Users → Add User**, or let them sign in with their media server under **Requests → Media Server**.
3. Tell them the address: `http://<this computer>:7879/requests`. When they sign in at the usual address, they also land there.
4. Decide about what they ask for under **Requests**. Choose the quality profile and folder when you approve.

Under **Requests → Request Settings** you choose the usual profiles and folders, the limits, and whether titles that aren't out yet are downloaded at their release or wait for you.

People see the library and the state of their requests. They don't see paths, settings or other people's requests.

### From Plex to Jellyfin, or both

Jellyfin and Plex can be connected at the same time. To move people from one to the other:

1. Connect the second server under **Requests → Media Server → Connect Another**. The first one stays.
2. Open **Requests → Users**, choose **Edit** beside a person, and choose who they are on each server. Both ways of signing in then lead to the same account, with its requests and permissions.
3. When they no longer need the old one, set it to **None**. Somebody without any link needs a password at Slayarr.

## The plugin for Jellyfin and Ferrofin

**[Slayarr Requests](https://github.com/JacobHepworth/Slayarr-Request)** adds a **Requests** tab to the web page of your media server. People can also report a file from the page of a film or episode. Apps that don't show the web page, such as those for TVs, have no tab.

> The plugin's own page names the version of Slayarr that each feature needs, with numbers from before the public release, such as 0.7.26. Slayarr 0.1.1 is newer than all of them and has every one of these features.

1. **Install it.** In the dashboard of the media server, open **Plugins → Repositories**, add the address for your server, and install **Slayarr Requests** from the catalogue.

   | Server | Address |
   | --- | --- |
   | Jellyfin 12.4 | `https://raw.githubusercontent.com/JacobHepworth/Slayarr-Request/manifests/jellyfin.json` |
   | Ferrofin 1.6.0 or 1.6.3 | `https://raw.githubusercontent.com/JacobHepworth/Slayarr-Request/manifests/ferrofin.json` |

2. **Ferrofin only:** allow the plugin to reach your private network with this environment variable.

   ```
   FERROFIN_WASM_PRIVATE_HTTP_ALLOW=5b0f6c1e-3d4a-4c57-9a52-7f1e2d9c8b30
   ```

3. **Restart** the media server.
4. **Connect it.** In Slayarr, open **Requests → Media Server** and connect Jellyfin. Choose Jellyfin for Ferrofin, too. Slayarr then gives the plugin its address and a key by itself.
5. **Reload** the web page of the media server. The tab is there.

If you would rather not connect the media server, choose **Generate Request Key** under **Requests → Request Settings**. Enter that key and Slayarr's address in the settings of the plugin, and choose **Test connection**.

**If the tab stays away:** the media server has to reach Slayarr at the address in the plugin. Between containers that is often `http://slayarr:7879`, not the address in your browser. If `SLAYARR_ALLOWED_HOSTS` is set, it has to include that name.

The key opens nothing but requests. Whoever has it can ask in the name of every person who uses the plugin, so keep it between the two servers.

## With Seerr

Seerr can use Slayarr as its Radarr and as its Sonarr:

1. In Slayarr, open **Settings → General**, choose **Generate API Key**, and switch on **Allow changes through the API**.
2. In Seerr, add a Radarr server with Slayarr's host, port `7879`, that key and the URL base `/radarr`.
3. Add a Sonarr server in the same way, with the URL base `/sonarr`.

The requests that Seerr sends are tested as a whole, but not with Seerr itself.
