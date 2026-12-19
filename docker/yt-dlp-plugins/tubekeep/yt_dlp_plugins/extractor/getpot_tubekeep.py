"""tubekeep's PO-token provider for yt-dlp: asks the tubekeep server, which asks a browser running the tubekeep
extension to mint the token with YouTube's own code (the WebPoClient on a youtube.com page), the way
yt-dlp-getpot-wpc does with a browser of its own. tubekeep passes the address and a key made at start:

    --extractor-args "youtubepot-tubekeep:base_url=http://127.0.0.1:8090/pot;key=..."

Without a browser standing by the server says so at once and yt-dlp goes on without a token.
"""

from __future__ import annotations

import json

from yt_dlp.extractor.youtube.pot.provider import (
    PoTokenContext,
    PoTokenProvider,
    PoTokenProviderError,
    PoTokenProviderRejectedRequest,
    PoTokenRequest,
    PoTokenResponse,
    register_preference,
    register_provider,
)
from yt_dlp.extractor.youtube.pot.utils import WEBPO_CLIENTS, get_webpo_content_binding
from yt_dlp.networking.common import Request
from yt_dlp.networking.exceptions import HTTPError

__version__ = '1.0.0'


@register_provider
class TubekeepPTP(PoTokenProvider):
    PROVIDER_VERSION = __version__
    PROVIDER_NAME = 'tubekeep'
    BUG_REPORT_LOCATION = 'https://github.com/alneb/tubekeep/issues'
    _SUPPORTED_CLIENTS = WEBPO_CLIENTS
    _SUPPORTED_CONTEXTS = (PoTokenContext.GVS, PoTokenContext.PLAYER, PoTokenContext.SUBS)
    # Only one request, to tubekeep on this machine; the browser makes none on yt-dlp's behalf.
    _SUPPORTED_EXTERNAL_REQUEST_FEATURES = None

    def is_available(self) -> bool:
        return bool(self._configuration_arg('base_url', default=[None])[0])

    def _real_request_pot(self, request: PoTokenRequest) -> PoTokenResponse:
        base_url = self._configuration_arg('base_url', default=[None])[0]
        key = self._configuration_arg('key', default=[''], casesense=True)[0]
        binding, binding_type = get_webpo_content_binding(request)
        if not binding:
            raise PoTokenProviderRejectedRequest('no content binding for this request')
        body = json.dumps({
            'content_binding': binding,
            'binding_type': getattr(binding_type, 'value', None),
            'context': request.context.value,
            'client': request.internal_client_name,
            'video_id': request.video_id,
        }).encode()
        try:
            response = self._request_webpage(
                Request(f'{base_url}/mint', data=body, headers={'Content-Type': 'application/json', 'X-Tubekeep-Key': key},
                        extensions={'timeout': 60.0}, proxies={'all': None}),
                pot_request=request,
                note=f'Asking tubekeep for a {request.context.value} PO Token for {request.internal_client_name}')
            answer = json.load(response)
        except HTTPError as e:
            try:
                message = json.load(e.response).get('error')
            except Exception:
                message = None
            # 503: no browser is standing by. Not an error: yt-dlp carries on without a token.
            if e.status == 503:
                raise PoTokenProviderRejectedRequest(message or 'no browser is standing by') from e
            raise PoTokenProviderError(f'tubekeep answered {e.status}: {message or e}') from e
        except Exception as e:
            raise PoTokenProviderError(f'tubekeep could not be asked: {e!r}') from e
        if answer.get('error') or not answer.get('po_token'):
            raise PoTokenProviderError(f'the browser could not make a token: {answer.get("error") or "empty answer"}')
        return PoTokenResponse(po_token=answer['po_token'], expires_at=answer.get('expires_at'))


@register_preference(TubekeepPTP)
def tubekeep_preference(provider, request):
    return 120
