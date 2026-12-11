ALTER TABLE saved_views ADD COLUMN settings jsonb;

-- Preserve the existing Map definitions while moving their settings together.
UPDATE saved_views v SET settings = jsonb_build_object(
    'search',v.filter,
    'location_column_id',v.location_column_id,
    'configuration_note',v.configuration_note,
    'filters',CASE WHEN v.include_empty_status OR cardinality(v.status_values)>0 THEN
        jsonb_build_array(jsonb_build_object(
            'column_id',coalesce((SELECT c.id::text FROM board_columns c
                WHERE c.board_id=v.board_id AND c.kind='status' AND c.state=0
                ORDER BY c.position,c.id LIMIT 1),'$legacy_status'),
            'operator',CASE WHEN v.include_empty_status THEN 'is_empty' ELSE 'equals' END,
            'values',CASE WHEN v.include_empty_status THEN '[]'::jsonb ELSE to_jsonb(v.status_values) END,
            'current_user',false,'relative_date',NULL))
        ELSE '[]'::jsonb END,
    'filter_mode','all','filter_group',NULL,'sorts','[]'::jsonb,
    'group_ids',v.group_ids,'hidden_column_ids','[]'::jsonb,
    'column_order','[]'::jsonb,'column_widths','[]'::jsonb,
    'collapsed_group_ids','[]'::jsonb,'presentation','grouped',
    'group_by_column_id',NULL,'show_empty_groups',false,
    'group_by_status_sort','label_order','group_by_direction','asc'
) WHERE v.kind='map';

ALTER TABLE saved_views ADD CONSTRAINT map_settings_required
    CHECK (kind<>'map' OR settings IS NOT NULL);
