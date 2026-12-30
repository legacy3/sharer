# Custom uploaders

ShareR can upload to any HTTP or HTTPS endpoint that follows this small contract. Choose **Your own server** under **Settings → Upload** and enter the **Server address**, or configure it from the command line:

```bash
ShareR --init https://uploads.example/upload
```

One optional request header can carry authentication. Its usual name, `Authorization`, is filled in; both the name and the value are needed. Enter them in the setup with **Send a header, such as an API key**, or later in **Settings**, **Upload**, with **Change…** beside **Key or token (header)**. On the command line:

```bash
ShareR --init https://uploads.example/upload --header "Authorization: Bearer token"
```

The header value is stored in ShareR's private per-user database. It is never written to logs.

An address can hold a key as well: a name or a password in front of the host, or something behind a question mark. ShareR then hides the whole address like a password, and the eye beside it shows it. A name or a password in front of the host is sent as the `Authorization` header, so ShareR refuses such an address together with a header of that name. Any other header can be added to it. On the command line, `--init ADDRESS --header ":"` removes a saved header.

Headers are bound to the endpoint where they were configured, including its scheme, host, port, path, and query parameters. Equivalent URL spellings (such as the default HTTPS port) share the same binding; fragments are ignored. Changing the endpoint clears the old header. Re-enter the header to authorize it for the new endpoint. Existing saved headers are bound to their existing endpoint when loaded after upgrading.

## Request

ShareR sends an HTTP `POST` with the file in a multipart field named `file`. An explicit deletion lifetime is added as a `time` query parameter in exact seconds. All other query parameters keep their order and spelling, except that characters such as a space, an apostrophe, or `ü` are percent-encoded. Any existing `time` parameters are replaced.

Custom lifetimes can range from 1 second to 1 week. Choose **Never** for **Ask the server to delete after**, or use `--time 0`, to omit the `time` parameter entirely (including any `time` already in the endpoint URL). This permits indefinite storage when the server supports it, but the server's retention policy may still delete uploads. ShareR cannot guarantee permanent storage.

Saved lifetimes remain unchanged when upgrading. The initial default remains 1 day; **Never** is an explicit choice.

If a local SOCKS5 proxy responds on `127.0.0.1:9050` or `127.0.0.1:9150`, uploads to your own server go through it like all others. An address such as `http://localhost:8080/upload` then leads to the computer at the other end of the proxy, and the proxy can refuse it or any other private address. ShareR never goes around the proxy in that case.

Uploads do not follow HTTP redirects. Configure the final upload endpoint directly. This applies to the built-in hosts as well as to your own server.

On macOS, ShareR encrypts with a part of the system that knows no TLS version after 1.2. A server that takes nothing but TLS 1.3 therefore cannot be reached from a Mac. Let it take TLS 1.2 as well if uploads come from there.

## Response

A successful upload returns JSON in this shape:

```json
{
  "data": {
    "originalName": "capture.png",
    "size": 12345,
    "link": "https://files.example/capture.png",
    "deleteLink": "https://files.example/delete/capture.png/token",
    "expiresAt": "2026-09-09T00:00:00Z"
  }
}
```

`link` and `deleteLink` must be absolute HTTP or HTTPS URLs. `deleteLink` can be empty. Otherwise it is a sensitive capability and should be impossible to guess. ShareR stores both links in local history. If both are the same link, ShareR copies neither and says that the only link would also delete the file. It treats such an upload as not confirmed, because the file may be public.

`originalName` can be any text, and `size` any whole number of bytes. History keeps the name that the file has on your computer. It shows the size of that file, or the size of what was sent if the file is gone.

`expiresAt` can be omitted or empty when the server does not report when the link expires. ShareR then shows no expiration.

Response bodies larger than 64 KiB are rejected.

## One-off overrides

The saved endpoint and request header can be replaced for one upload:

```bash
ShareR archive.tar.zst --uploader-url https://other.example/upload
ShareR archive.tar.zst --header "Authorization: Bearer token"
ShareR archive.tar.zst --uploader-url https://other.example/upload --header "Authorization: Bearer other-token"
ShareR archive.tar.zst --time 0
```

An endpoint override does not forward a saved header to a different endpoint. An explicit `--header` authorizes that header for the endpoint used by this command.

Use `ShareR --help` for the complete CLI reference.
