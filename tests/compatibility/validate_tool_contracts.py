"""Development-only JSON Schema checks; no device operations or production worker."""
import json
import re
from datetime import datetime
from pathlib import Path
from jsonschema import Draft202012Validator, FormatChecker

ROOT = Path(__file__).resolve().parents[2]
CATALOG = json.loads((ROOT / 'docs/compatibility/tool-contracts.v1.json').read_text())
TOOLS = CATALOG['tools']
EXPECTED = set('''list_devices who_am_i get_tool_result list_remote_tool_calls shutdown get_config set_config_value read_file read_multiple_files write_file write_pdf create_directory list_directory move_file start_search get_more_search_results stop_search list_searches get_file_info edit_block start_process read_process_output interact_with_process force_terminate list_sessions list_processes kill_process get_usage_stats get_recent_tool_calls review_device_call search_remote_support read_remote_support_article report_remote_support_outcome'''.split())
COUNTS = {'request':0,'response':0,'error_response':0,'negative':0}
FORMATS = FormatChecker()


@FORMATS.checks('date-time', raises=ValueError)
def check_timestamp(value):
    if not isinstance(value, str):
        return True
    if not re.fullmatch(r'\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})', value):
        return False
    datetime.fromisoformat(value.replace('Z', '+00:00'))
    return True


def validator(schema):
    root = {'$schema':CATALOG['schema_dialect'],'$defs':CATALOG['$defs'],**schema}
    Draft202012Validator.check_schema(root)
    return Draft202012Validator(root,format_checker=FORMATS)


def accept(v, instance, label, category):
    errors = list(v.iter_errors(instance))
    assert not errors, f'{label}: {errors[0].message if errors else ""}'
    COUNTS[category] += 1


def reject(v, instance, label):
    assert not v.is_valid(instance), f'{label}: accepted invalid value'
    COUNTS['negative'] += 1


def main():
    assert set(TOOLS) == EXPECTED and len(TOOLS) == 33
    assert sum(t['status']=='vendor_only' for t in TOOLS.values()) == 3
    assert sum(t['status']=='deferred' for t in TOOLS.values()) == 1
    error = {'ok':False,'error':{'code':'permission_denied','message':'Fixture denied','retry':'never','correlation_id':'22222222-2222-4222-8222-222222222222'}}
    for name, tool in TOOLS.items():
        assert tool['scope'] and tool['priority'] in ('P0','P1','P2','P3')
        req, res = validator(tool['request']), validator(tool['response'])
        sample, answer = tool['example_request'], tool['example_response']
        accept(req,sample,name+' request','request')
        accept(res,answer,name+' response','response')
        accept(res,error,name+' error','error_response')
        reject(req,dict(sample,link_id='unexpected'),name+' connector-only field')
        reject(req,dict(sample,unexpected=True),name+' extra input')
        reject(res,dict(answer,unexpected=True),name+' extra output')
        reject(res,{'ok':False,'error':dict(error['error'],code='invented')},name+' unknown error')
        for case in tool.get('reject_examples',[]):
            reject(req,case,name+' boundary')
        if tool['status']=='vendor_only':
            reject(res,{'ok':True,'data':{}},name+' forbidden success')
    # Explicit checks for formats and lifecycle semantics.
    reject(validator({'$ref':'#/$defs/id'}),'not-a-uuid','invalid UUID')
    reject(validator({'$ref':'#/$defs/date_time'}),'not-a-date','invalid date')
    job=TOOLS['get_tool_result']['example_response']['data']['job']
    reject(validator({'$ref':'#/$defs/job'}),dict(job,exit_code=0),'running exit code')
    reject(validator({'$ref':'#/$defs/job'}),dict(job,state='failed',error=None),'failed without error')
    output=TOOLS['read_process_output']['example_response']['data']['output']
    reject(validator({'$ref':'#/$defs/output_page'}),dict(output,has_more=True,next_cursor=None),'missing continuation cursor')
    print('PASS 33 tool names; 29 planned, 1 deferred, 3 vendor-only')
    print('PASS', ', '.join(f'{v} {k}' for k,v in COUNTS.items()), f'({sum(COUNTS.values())} checks)')


if __name__ == '__main__':
    main()
