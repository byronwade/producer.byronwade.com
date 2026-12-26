# Runway

Written from Runway's public API documentation, read on December 21 and 22, 2026. No request has been sent to Runway.

You need an API key from https://dev.runway.com. API credit is separate from a Runway app plan.

## Models and prices

Runway charges in credits, at 1 credit for $0.01: https://docs.dev.runwayml.com/guides/pricing

| Model | Credits a second | Price a second |
|---|---|---|
| Gen-4.5 | 12 | $0.12 |
| Gen-4 Turbo | 5 | $0.05 |
| Google Veo 3.1 | 40 with sound, 20 without | $0.40, $0.20 |
| Google Veo 3.1 Fast | 15 with sound, 10 without | $0.15, $0.10 |

When a clip ends, Runway says how many credits it charged. Studio shows the credits, never turns them into dollars, and asks you what they cost. Until you answer, your estimate counts and Studio starts no other paid clip with this connection. If you buy credits at another price, correct the prices in Models.

Veo has one way for each size, because Runway takes size and shape as one value.

**Cancelling:** the same call deletes a finished clip, so Studio checks first and does not send it for a clip that is done.

## Where finished clips are

The host that finished clips are downloaded from was found only in an example answer, which shows `dnznrvs05pmza.cloudfront.net`. Nothing was found that says it is always this one. When a clip is ready, Studio shows you its address and downloads the clip after you allow that. Your key is not sent there. You allow each host once for this plugin, and you can take it back in Models.

## When an answer is lost

This plugin has no search for a clip whose number never arrived, so Studio cannot look for one when the answer is lost. Runway may still make the clip and charge for it. Studio never sends a request again by itself.

Your estimate counts for the day on which the clip was sent, for good. It also counts on each later day until you tell Studio what the clip cost. The usage page of your Runway account shows that. The charge can come late, so an empty page proves nothing for about an hour after the clip was sent. Making the shot again can cost twice.

## Pages read

https://docs.dev.runwayml.com: the API reference, pricing, inputs, outputs, task failures, errors and rate limits.

## Left out

- References, video as input, and other models offered through Runway.
- Uploads. Pictures go inside the request, which limits them to 3.3 MB each.
- Runway names families of safety codes such as `SAFETY.INPUT.*` and `SAFETY.OUTPUT.*`. The plugin format matches whole codes, so only the ones the documentation spells out are listed. Others show as a failed clip with Runway's own words.
