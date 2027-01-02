# Bazarr

**Slayarr is meant to become a replacement for Bazarr, but isn't one yet.** Version 0.1.4 is far from parity: it doesn't search for subtitles, and has no subtitle providers. Until it does, run Bazarr beside it. This page says what works today, what is missing, and how to use the two together.

## What Slayarr does

| | In 0.1.4 |
| --- | --- |
| Import subtitles that come with a download | Yes, if switched on. They are renamed and recycled with their video |
| Keep the language, and marks such as forced, in the file name | Yes |
| Show the subtitles inside a video file | Yes, on the page of the film or episode |
| Accept or refuse releases with subtitles in the picture | Yes, for films, under **Settings → Indexers** |
| Report missing or wrong subtitles | Yes, on the [request page](requests.md) |
| Search for missing subtitles | Not yet |
| Language profiles for subtitles, scores and upgrades | Not yet |
| Adjust the timing of subtitles | Not yet |

To import subtitles, open **Settings → Media Management**, switch on **Import Extra Files**, and list the extensions, such as `srt, ass`.

## Future plans

Slayarr is meant to look for subtitles itself, so that a second application isn't needed. **None of this is in 0.1.4**, and there is no date for it. The plan follows what Bazarr does:

- **Providers you choose.** You switch on the subtitle services you want, and enter your own account or key where one is needed. None is active before that.
- **Languages.** You say which languages you want for films and series, and Slayarr shows what is missing.
- **Matching.** What a provider offers is scored against the name and details of your file, and the best match is taken.
- **Search.** Missing subtitles are looked for by themselves, or by hand from the page of a film or episode.
- **Upgrades and timing.** A better match can replace an earlier one, and timing that is off can be corrected.

Providers have limits and terms of their own. Requests to them will go through the same [queue](networking.md#outgoing-requests) as everything else, and keep to those limits.

## Run Bazarr beside it

Bazarr reads its library from Radarr and Sonarr. Slayarr offers both APIs, so Bazarr can be pointed at it.

> This has not been tested, neither with Bazarr nor with a stand-in. Try it with a few titles first.

1. In Slayarr, open **Settings → General** and choose **Generate API Key**. Bazarr should only need to read, so leave changes through the API off at first.
2. In Bazarr, switch on Sonarr with Slayarr's address, port `7879`, the key and the base URL `/sonarr`.
3. Do the same for Radarr, with the base URL `/radarr`.
4. Give Bazarr the same media folder. Slayarr's container has it at `/app/media`. If Bazarr has it elsewhere, add path mappings there.

Bazarr writes its subtitles beside the videos, where your media server finds them.
