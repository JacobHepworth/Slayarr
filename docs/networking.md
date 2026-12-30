# Networking

Slayarr does in one process what used to be several services talking to each other. That changed how it handles connections. This page explains the decisions, and how to set up a reverse proxy and the tunnel.

## Decisions

| Decision | Why |
| --- | --- |
| One port for everything | The web page, the request page, the APIs of Radarr and Sonarr and live updates share port 7879. There are no calls between services, and one address to protect |
| An HTTP server of its own | Slow visitors can't keep the others waiting, and connections, sizes and waiting times have limits |
| Ambiguous requests are refused | A request that a proxy and Slayarr could read in two different ways is not answered |
| Proxies are only believed if you name them | Anybody can claim to be a proxy, so the forwarded headers count only from addresses you trust |
| One queue for outgoing requests | Films, series, lists and searches can't add up to more than a service allows |
| The tunnel runs inside Slayarr | It needs no extra container, no `NET_ADMIN` and no kernel module |
| The tunnel fails closed | With the kill switch, a broken tunnel stops requests instead of sending them directly |

## Incoming connections

Everybody signs in, with an account of Slayarr's own or from a media server. An OpenID Connect provider can sign in the administrator.

Without `SLAYARR_ALLOWED_HOSTS`, Slayarr answers to every name with its own port, such as `nas.local:7879`. With it, only to the names listed.

### Behind a reverse proxy

Create the administrator's account first, and use a name of its own, such as `slayarr.example.com`.

1. In `docker-compose.yml`, publish the port as `127.0.0.1:7879:7879`, so that nobody can go around the proxy. If the proxy is a container, share a Docker network with it and publish no port.
2. Set `SLAYARR_ALLOWED_HOSTS` to the name used in the browser, with its port unless that is 443 or 80.
3. Set `SLAYARR_TRUSTED_NETWORKS` to where the proxy's requests come from, such as `172.16.0.0/12` for Docker's own networks. Without it, signing in over HTTPS fails, and **System → Status** shows the address to add.
4. Let the proxy pass on WebSockets, `Host`, `X-Forwarded-Proto` and `X-Forwarded-For`.

For NGINX:

```nginx
# In the http block
map $http_upgrade $connection_upgrade { default upgrade; '' close; }

# In the server block for your name
client_max_body_size 130m;
add_header Strict-Transport-Security "max-age=63072000" always;
location / {
    proxy_pass http://127.0.0.1:7879;
    proxy_http_version 1.1;
    proxy_set_header Host $http_host;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection $connection_upgrade;
    proxy_read_timeout 120s;
}
```

### How it is hardened

A reverse proxy opens Slayarr to people you don't know, and it hides who they are: every request seems to come from the proxy. These are the measures against both, and why they are there.

**Who is asking**

- **Proxies have to be named.** `X-Forwarded-For` and `X-Forwarded-Proto` are only headers, and anybody can send them. They count from this computer and from `SLAYARR_TRUSTED_NETWORKS`, and are ignored from everywhere else.
- **The nearest address counts.** `X-Forwarded-For` is read from its end, past the proxies you trust, to the first address you don't. What stands further in front could be made up by the visitor.
- **Host names are checked.** With `SLAYARR_ALLOWED_HOSTS`, a request for any other name is refused. That also stops a website that points its own name at your server. The first refused name is written to the log.
- **Half a setup is reported.** If a proxy says it forwards HTTPS but isn't trusted, or a trusted one is used without allowed hosts, **System → Status** says what to set.

**Signing in**

- **Guesses are limited twice.** After five wrong passwords or codes in a minute, that visitor waits. After twenty at one account, from anywhere, everybody who tries that account waits. With IPv6, a visitor is a whole /64 network.
- **The first account needs a code.** With `SLAYARR_SETUP_CODE`, a new installation asks for a code from its log. Nobody can claim it by being faster than you.
- **Cookies stay where they belong.** Scripts can't read them, other sites can't send them along with a form, they keep to the URL base, and over HTTPS they are never sent without it.

**What a connection may do**

| Limit | Value |
| --- | --- |
| Connections at a time | 256. For one more, the one that has waited longest is closed |
| First line and headers | 64 KiB |
| Body from somebody who isn't signed in | 64 KiB |
| Body from somebody who is signed in, such as a backup | About 128 MiB |
| Time to send the request | 20 seconds for the headers and the first 64 KiB |
| Quiet time between two requests | 75 seconds |

- **Slow visitors keep nobody waiting.** A request reaches the part that does the work only once its beginning has arrived.
- **Requests have one meaning.** If the length of a request or its host is ambiguous, it is refused. Otherwise the proxy and Slayarr could disagree about where one request ends and the next begins.

**What a page may do**

- **Only its own script runs.** The content security policy names each script by its checksum, and allows no others and no other hosts.
- **Pages can't be put in a frame** on another site, and other sites can't start actions such as the download of a backup.

**If something does get through**

The supplied `docker-compose.yml` leaves little to work with: the system of the container is read-only, privileges can't be raised, and only four rights remain, for the owners and permissions of media files. Set `SLAYARR_DISABLE_SCRIPTS` to `1` if you don't use import scripts or Custom Script connections, and `user` to run without root.

**What is left to you:** HTTPS and its certificate, `Strict-Transport-Security`, updates, and who gets an account. Slayarr doesn't send `Strict-Transport-Security` itself, because browsers would then refuse plain HTTP for every other service on the same name. If only your household needs access, a VPN to your home is safer than an address that everybody can reach.

These measures have acceptance tests of their own, with a simulated proxy. They have not been reviewed by an independent security expert.

### Below a path

To serve Slayarr below a path, set **URL Base** under **Settings → General** and restart it. Programs should send their API key in the `X-Api-Key` header, because an address ends up in the proxy's log.

## Outgoing requests

Every service has a lane of its own, told apart by host and port. A service that fails, or asks for a pause, is left alone for as long as it says. The others go on.

| Service | Pace |
| --- | --- |
| TMDB | One request at a time, at least half a second apart, and 1,200 an hour at most. Metadata and posters share this |
| Indexers, download clients, webhooks | At least a quarter of a second apart for each service |
| TheXEM | At least a second apart, and each list once a day |

The pauses survive a restart. They are kept without keys, paths or contents.

### Proxy

Under **Settings → General → Proxy**, requests to other services can go through an HTTP, SOCKS4 or SOCKS5 proxy, or through WireGuard. **Bypass Proxy for Local Addresses** is on at first.

### WireGuard

1. Under **Proxy**, switch on **Use Proxy** and choose **WireGuard**.
2. Paste a configuration with `[Interface]` and `[Peer]`, as your provider or your own server gives it. Saved private keys are never shown again.
3. Leave **Kill Switch** on unless you want requests to go out directly while the tunnel is down.

- **It only carries Slayarr's own requests.** Your download client and other containers don't use it.
- Names are looked up inside the tunnel, at the DNS server of the configuration. If it names none, that is Cloudflare's `1.1.1.1`.
- With **Bypass Proxy for Local Addresses**, addresses of your home network such as `192.168.1.5`, and names without a dot, are reached directly. Clients and media servers on your network need this.
- A tunnel that doesn't work is shown under **System → Status**.

The tunnel and its kill switch are tested against a simulated WireGuard peer.
