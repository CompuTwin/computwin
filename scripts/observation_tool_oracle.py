"""Independent page relationships for the observation contract gate, without I/O."""
from datetime import datetime
import json


def semantic_errors(value, reference, record_errors, context=None, wire_bytes=None):
    errors, context = [], context or {}
    file, _, definition = reference.partition('#/$defs/')

    def check(ok, reason):
        if not ok:
            errors.append(reason)

    def limits(item):
        check(item['default_page_size'] <= item['max_page_size'], 'default page exceeds maximum')

    def page(item):
        end = item['offset'] + item['returned_count']
        check(end <= item['total_count'], 'page extends beyond retained records')
        check((item['next_cursor'] is not None) == (end < item['total_count']), 'cursor disagrees with remaining records')
        check(item['returned_count'] > 0 or item['offset'] == item['total_count'] == 0, 'empty page skips records')

    def view(item, current=None, layout=None):
        record = item['record']
        errors.extend(record_errors(record, 'envelope.schema.json', layout))
        minimum = len(json.dumps(record, ensure_ascii=False, separators=(',', ':')).encode())
        check(minimum <= item['json_bytes'], 'receipt smaller than record content')
        binding_id = record['subject'].get('binding_id')
        if record['runtime_binding'] is not None:
            binding = {'state': 'unverified', 'assertion': record['runtime_binding']}
            if binding_id is not None:
                binding['binding_id'] = binding_id
        else:
            binding = {'state': 'unbound'} if binding_id is None else {'state': 'declared', 'binding_id': binding_id}
        check(item['binding'] == binding, 'binding evidence changed')
        check((item['freshness'] == 'current') == (not item['stale_reasons']), 'incorrect freshness label')
        check(not {'build_unknown', 'build_changed'} <= set(item['stale_reasons']), 'contradictory build reasons')
        if current is None:
            return
        check(record['subject']['source_uri'] == current['source_uri'], 'wrong source URI')
        reasons = []
        if record['subject']['source_sha256'] != current['source_sha256']:
            reasons.append('source_changed')
        if current['build_fingerprint'] is None:
            reasons.append('build_unknown')
        elif current['build_fingerprint'] != (record['build'] or {}).get('fingerprint'):
            reasons.append('build_changed')
        if record['machine_fingerprint'] is not None and record['machine_fingerprint'] != current['machine_fingerprint']:
            reasons.append('machine_changed')
        check(item['stale_reasons'] == reasons, 'classification contradicts current inputs')

    def selection(item):
        for key in ['created_at', 'expires_at']:
            errors.extend(record_errors(item[key], 'common.schema.json#/$defs/Timestamp'))
        try:
            lifetime = (datetime.fromisoformat(item['expires_at']) - datetime.fromisoformat(item['created_at'])).total_seconds() * 1000
        except ValueError:
            lifetime = 0
        check(lifetime > 0, 'expiry does not follow creation')
        check(lifetime <= 900000, 'expiry exceeds the absolute lifetime')
        check(item['current']['source_uri'] == item['query']['source_uri'], 'current/query source mismatch')
        return lifetime

    if file == 'get-observations.request.schema.json':
        if 'limits' in context and 'page_size' in value:
            check(value['page_size'] <= context['limits']['max_page_size'], 'request exceeds configured page count')
        return errors
    if definition and definition not in ['Success', 'Error']:
        if definition == 'Limits':
            limits(value)
        elif definition == 'Page':
            page(value)
        elif definition == 'View':
            view(value)
        elif definition == 'Context':
            selection(value)
        return errors
    limits(value['limits'])
    if wire_bytes is not None:
        check(wire_bytes <= value['limits']['max_payload_bytes'], 'response exceeds payload ceiling')
    if 'limits' in context:
        check(all(value['limits'][key] == context['limits'][key] for key in
                  ['default_page_size', 'max_page_size', 'max_payload_bytes', 'max_record_bytes', 'cursor_ttl_ms']), 'response/configured limits differ')
    request = context.get('request')
    if value['status'] == 'error':
        if request:
            for key in ['source_uri', 'run_id']:
                if key in request and key in value['error']:
                    check(value['error'][key] == request[key], 'error contradicts request')
        return errors
    data, result_page = value['context'], value['page']
    current, query = data['current'], data['query']
    check(selection(data) <= value['limits']['cursor_ttl_ms'], 'expiry exceeds advertised lifetime')
    page(result_page)
    check(len(value['items']) <= query['page_size'] <= value['limits']['max_page_size'], 'page count exceeds request or limits')
    check(result_page['returned_count'] == len(value['items']), 'returned count differs from record count')
    if request:
        expected_query = {'source_uri': request['source_uri'], 'run_id': request.get('run_id'),
                          'include_historical': request.get('include_historical', False),
                          'page_size': request.get('page_size', value['limits']['default_page_size'])}
        check(all(query[key] == item for key, item in expected_query.items()), 'query differs from request')
        if 'expected_source_sha256' in request:
            check(current['source_sha256'] == request['expected_source_sha256'], 'unexpected source revision')
        if 'cursor' in request:
            check(result_page['offset'] > 0 and result_page['next_cursor'] != request['cursor'], 'continuation did not advance')
        else:
            check(result_page['offset'] == 0, 'first page skipped records')
    if value['state'] == 'empty':
        check(value['layout'] is None and value['run_id'] is None and not value['items'] and result_page['total_count'] == 0 and value['empty_reason'] is not None,
              'empty result contains records or lacks a reason')
        check(value['empty_reason'] != 'no_current_observations' or not query['include_historical'], 'history hidden despite inclusion')
        check(value['empty_reason'] != 'no_observations' or query['run_id'] is None, 'missing explicit run needs error')
        return errors
    check(value['empty_reason'] is None and value['run_id'] is not None and value['layout'] is not None and bool(value['items']), 'available result lacks evidence')
    if value['layout'] is None:
        return errors
    declared = value['layout']['record']
    check(declared['payload']['kind'] == 'c_layout', 'sample used as layout')
    view(value['layout'], current)
    check(value['layout']['json_bytes'] <= value['limits']['max_record_bytes'], 'layout exceeds record ceiling')
    check(declared['run_id'] == value['run_id'] and query['run_id'] in [None, value['run_id']], 'run mismatch')
    check(query['include_historical'] or value['layout']['freshness'] == 'current', 'historical layout without opt-in')
    if declared['payload']['kind'] != 'c_layout':
        return errors
    if result_page['offset'] == 0:
        check(bool(value['items']) and value['items'][0]['record']['payload']['kind'] == 'c_layout', 'first page lacks layout')
    sequences = [int(item['record']['sequence']) for item in value['items']]
    check(all(a < b for a, b in zip(sequences, sequences[1:])), 'sequences reversed or duplicated')
    for item in value['items']:
        record = item['record']
        view(item, current, declared if record['payload']['kind'] == 'c_field_bytes' else None)
        check(item['json_bytes'] <= value['limits']['max_record_bytes'], 'record exceeds ceiling')
        check(record['run_id'] == value['run_id'], 'mixed runs')
        if record['payload']['kind'] == 'c_layout':
            check(item == value['layout'], 'mixed layouts or changed repeated evidence')
        check(query['include_historical'] or item['freshness'] == 'current', 'historical record without opt-in')
    return errors
