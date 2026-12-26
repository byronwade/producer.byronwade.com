# Replicate

Google Veo 3.1 and Seedance 2.0 through Replicate. Written from Replicate's public documentation and model pages, read on December 21 and 22, 2026. No request has been sent to Replicate.

You need an API token from https://replicate.com/account/api-tokens

## Models and prices

US dollars for each second, from each model's own page.

| Model | Price a second | Page |
|---|---|---|
| Google Veo 3.1 | 0.40 with sound, 0.20 without | https://replicate.com/google/veo-3.1 |
| Google Veo 3.1 Fast | 0.15 with sound, 0.10 without | https://replicate.com/google/veo-3.1-fast |
| Seedance 2.0 | 0.08 at 480p, 0.18 at 720p, 0.45 at 1080p, 1.00 at 4k | https://replicate.com/bytedance/seedance-2.0 |

## Get your clip within an hour

Replicate deletes the files of a clip about an hour after it is made (https://replicate.com/docs/reference/http). Keep Studio open until the clip is downloaded. If Studio was closed for longer, it says that the clip has expired, and Replicate may still have charged for it.

## Where your token goes

Only to `api.replicate.com`. Replicate says that finished files need it too, but Studio never sends a token to a download host such as `replicate.delivery`. If the host asks for it, the download will not work. The clip then stays at Replicate, and its cost still counts.

## When an answer is lost

This plugin has no search for a clip whose number never arrived, so Studio cannot look for one when the answer is lost. Replicate may still make the clip and charge for it. Studio never sends a request again by itself.

Your estimate counts for the day on which the clip was sent, for good. It also counts on each later day until you tell Studio what the clip cost. The usage page of your Replicate account shows that. The charge can come late, so an empty page proves nothing for about an hour after the clip was sent. Making the shot again can cost twice.

## Pages read

https://replicate.com/docs/reference/http, the pages under https://replicate.com/docs/topics/predictions/ and https://replicate.com/docs/topics/billing, and the model pages above.

## Left out

- Pictures over 250 KB. One page allows 256 KB inside a request and another 1 MB, so the plugin uses the lower. Larger ones need an upload first, which plugins cannot do.
- Every other model on Replicate. Copy this plugin to add one: `GUIDE.md` in Studio's source shows how.
- Video and sound as references.
