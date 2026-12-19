use super::*;
use postgres::types::ToSql;
use std::collections::{BTreeMap, HashSet};
mod charts;
pub(super) mod table;
pub(super) use charts::chart_report;

#[derive(Clone)]
pub(super) struct Label {
    pub(super) id: String,
    pub(super) name: String,
    color: String,
    position: i64,
    active: bool,
}

#[derive(Clone)]
pub(super) struct Column {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) active: bool,
    pub(super) position: i64,
    pub(super) legacy_field: Option<String>,
    pub(super) is_imported_connection: bool,
    across_board: bool,
    descending: bool,
    pub(super) labels: Vec<Label>,
}

pub(super) struct Schema {
    pub(super) columns: BTreeMap<String, Column>,
    pub(super) groups: BTreeMap<String, (String, bool)>,
    people: Vec<ViewPrincipal>,
}

fn rejected(code: &'static str) -> ViewError {
    ViewError::Validation(code)
}

impl Schema {
    pub(super) fn read(
        db: &mut impl GenericClient,
        board: BoardId,
        actor: Uuid,
        retained: &[String],
    ) -> Result<Self, ViewError> {
        let mut columns = BTreeMap::new();
        for row in db.query("SELECT id::text,title,kind,state,auto_number_across_board,auto_number_descending,position,legacy_field,is_imported_connection FROM board_columns WHERE board_id=$1", &[&board.as_uuid()]).map_err(ViewError::Database)? {
            let column = Column { id: row.get(0), name: row.get(1), kind: row.get(2), active: row.get::<_,i16>(3)==0, across_board: row.get(4), descending: row.get(5), position:row.get(6), legacy_field:row.get(7), is_imported_connection:row.get(8), labels: Vec::new() };
            columns.insert(column.id.clone(), column);
        }
        for row in db.query("SELECT l.column_id::text,l.key,l.label,l.color,l.position::bigint,l.state=0 FROM status_labels l JOIN board_columns c ON c.id=l.column_id WHERE c.board_id=$1 UNION ALL SELECT o.column_id::text,o.id,o.name,o.color,o.position::bigint,NOT o.archived FROM dropdown_options o JOIN board_columns c ON c.id=o.column_id WHERE c.board_id=$1", &[&board.as_uuid()]).map_err(ViewError::Database)? {
            if let Some(column) = columns.get_mut(&row.get::<_,String>(0)) {
                column.labels.push(Label { id: row.get(1), name: row.get(2), color: row.get(3), position: row.get(4), active: row.get(5) });
            }
        }
        for column in columns.values_mut() {
            column
                .labels
                .sort_by_key(|label| (label.position, label.id.clone()));
        }
        let groups = db
            .query(
                "SELECT id,name,active AND NOT deleted FROM board_groups WHERE board_id=$1",
                &[&board.as_uuid()],
            )
            .map_err(ViewError::Database)?
            .into_iter()
            .map(|row| (row.get(0), (row.get(1), row.get(2))))
            .collect();
        Ok(Self {
            columns,
            groups,
            people: view_principals(
                db,
                board,
                actor,
                &retained
                    .iter()
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>(),
            )?,
        })
    }

    fn kind(&self, id: &str) -> Result<&str, ViewError> {
        if matches!(id, "$name" | "$group") {
            return Ok("text");
        }
        self.columns
            .get(id)
            .map(|column| query_kind(&column.kind))
            .ok_or_else(|| rejected("view_column"))
    }
}

fn query_kind(kind: &str) -> &str {
    match kind {
        "week" | "timeline" | "creation_log" | "last_updated" => "date",
        "item_id" | "long_text" | "email" | "phone" | "hour" | "color_picker" | "world_clock" => {
            "text"
        }
        "time_tracking" | "rating" | "auto_number" | "vote" | "progress_tracking" => "number",
        kind => kind,
    }
}

fn leaves<'a>(settings: &'a ViewSettings) -> Result<Vec<&'a ViewFilter>, ViewError> {
    let mut filters: Vec<_> = settings.filters.iter().collect();
    if filters.len() > 30 {
        return Err(rejected("view_filter_total"));
    }
    fn read<'a>(
        group: &'a ViewFilterGroup,
        depth: usize,
        count: &mut usize,
        filters: &mut Vec<&'a ViewFilter>,
    ) -> Result<(), ViewError> {
        *count += 1;
        if depth > 4 || *count > 30 {
            return Err(rejected("view_tree_limits"));
        }
        if group.filters.is_empty() && group.groups.is_empty() {
            return Err(rejected("view_tree_group"));
        }
        if filters.len() + group.filters.len() > 30 {
            return Err(rejected("view_filter_total"));
        }
        filters.extend(group.filters.iter());
        for child in &group.groups {
            read(child, depth + 1, count, filters)?;
        }
        Ok(())
    }
    if let Some(group) = &settings.filter_group {
        read(group, 1, &mut 0, &mut filters)?;
    }
    Ok(filters)
}

pub(super) fn validate(
    db: &mut impl GenericClient,
    board: BoardId,
    actor: Uuid,
    settings: &ViewSettings,
    saving: bool,
) -> Result<(), ViewError> {
    let filters = leaves(settings)?;
    let mut retained = filters
        .iter()
        .flat_map(|filter| filter.values.iter().cloned())
        .collect::<Vec<_>>();
    for widget in &settings.chart_widgets {
        retained.extend(
            leaves(&widget.query_settings())?
                .into_iter()
                .flat_map(|filter| filter.values.clone()),
        );
    }
    let schema = Schema::read(db, board, actor, &retained)?;
    validate_schema(&schema, settings, &filters, saving)
}

fn validate_schema(
    schema: &Schema,
    settings: &ViewSettings,
    filters: &[&ViewFilter],
    _saving: bool,
) -> Result<(), ViewError> {
    if let Some(form) = &settings.form {
        super::forms::validate_with_schema(form, schema)?;
    }
    use ViewFilterOperator::*;
    if settings.chart_widgets.len() > 30
        || settings.sorts.len() > 10
        || settings.search.encode_utf16().count() > 240
        || settings
            .configuration_note
            .as_ref()
            .is_some_and(|note| note.encode_utf16().count() > 2000)
    {
        return Err(rejected("view_limits"));
    }
    let identities = |ids: &[String], groups: bool| -> Result<(), ViewError> {
        if ids.len() > 500 || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
            return Err(rejected("view_resources"));
        }
        if ids.iter().any(|id| {
            if groups {
                !schema.groups.contains_key(id)
            } else {
                id != "$name" && !schema.columns.contains_key(id)
            }
        }) {
            return Err(rejected("view_resource"));
        }
        Ok(())
    };
    identities(&settings.group_ids, true)?;
    identities(&settings.hidden_column_ids, false)?;
    identities(&settings.column_order, false)?;
    let mut widget_ids = HashSet::new();
    for widget in &settings.chart_widgets {
        if widget.id.trim().is_empty()
            || widget.id.encode_utf16().count() > 100
            || !widget_ids.insert(&widget.id)
            || widget.name.trim().is_empty()
            || widget.name.encode_utf16().count() > 160
            || widget
                .configuration_note
                .as_ref()
                .is_some_and(|note| note.encode_utf16().count() > 2000)
        {
            return Err(rejected("view_chart_widget"));
        }
        let widget_settings = widget.query_settings();
        let widget_filters = leaves(&widget_settings)?;
        validate_schema(schema, &widget_settings, &widget_filters, _saving)?;
        if widget.kind == ChartWidgetKind::Map {
            if widget
                .breakdown_column_id
                .as_ref()
                .is_none_or(|id| schema.kind(id).ok() != Some("location"))
            {
                return Err(rejected("view_chart_location"));
            }
            if widget.date_column_id.is_some()
                || widget.stack_column_id.is_some()
                || widget.value_column_id.is_some()
                || widget.aggregation != ChartAggregationKind::Count
                || widget.include_empty
            {
                return Err(rejected("view_chart_map"));
            }
            continue;
        }
        if widget.aggregation != ChartAggregationKind::Count && widget.value_column_id.is_none() {
            return Err(rejected("view_chart_value"));
        }
        if let Some(id) = &widget.value_column_id {
            if !matches!(schema.kind(id)?, "number" | "formula") {
                return Err(rejected("view_chart_value"));
            }
        }
        if widget.kind != ChartWidgetKind::Number
            && widget.breakdown_column_id.is_none()
            && widget.date_column_id.is_none()
        {
            return Err(rejected("view_chart_axis"));
        }
        if let Some(id) = &widget.breakdown_column_id {
            if matches!(schema.kind(id)?, "formula" | "files" | "doc") {
                return Err(rejected("view_chart_axis"));
            }
        }
        if let Some(id) = &widget.date_column_id {
            if schema.kind(id)? != "date" {
                return Err(rejected("view_chart_date"));
            }
        }
        if let Some(id) = &widget.stack_column_id {
            if !matches!(
                schema.kind(id)?,
                "people" | "status" | "dropdown" | "text" | "checkbox"
            ) {
                return Err(rejected("view_chart_stack"));
            }
        }
    }
    for filter in filters {
        if filter.values.len() > 100
            || filter
                .values
                .iter()
                .any(|value| value.encode_utf16().count() > 1000)
        {
            return Err(rejected("view_filter_values"));
        }
        let kind = schema.kind(&filter.column_id)?;
        match kind {
            "mirror" => return Err(rejected("view_filter_mirror")),
            "button" => return Err(rejected("view_filter_button")),
            "formula" => return Err(rejected("view_filter_formula")),
            "files" | "doc" => return Err(rejected("view_filter_files")),
            _ => {}
        }
        if filter.column_id == "$group"
            && (!matches!(filter.operator, Equals | NotEquals | IsEmpty | IsNotEmpty)
                || filter
                    .values
                    .iter()
                    .any(|id| !schema.groups.contains_key(id)))
        {
            return Err(rejected("view_group_filter"));
        }
        if filter.current_user && (kind != "people" || filter.relative_date.is_some()) {
            return Err(rejected("view_current_user"));
        }
        if filter.relative_date.is_some() && kind != "date" {
            return Err(rejected("view_relative_date"));
        }
        if matches!(filter.operator, IsEmpty | IsNotEmpty) {
            if !filter.values.is_empty() || filter.current_user || filter.relative_date.is_some() {
                return Err(rejected("view_empty_comparison"));
            }
            continue;
        }
        if !filter.current_user && filter.relative_date.is_none() && filter.values.is_empty() {
            return Err(rejected("view_filter_value"));
        }
        if filter.values.iter().any(|value| value.trim().is_empty()) {
            return Err(rejected("view_filter_nonempty"));
        }
        let allowed = match kind {
            "text" | "extract_info" | "link" | "location" | "country" => {
                matches!(filter.operator, Equals | NotEquals | Contains | NotContains)
            }
            "status" | "checkbox" => matches!(filter.operator, Equals | NotEquals),
            "people" | "dropdown" | "tags" => matches!(
                filter.operator,
                Equals | NotEquals | Contains | NotContains | ContainsAll
            ),
            "number" => matches!(
                filter.operator,
                Equals | NotEquals | LessThan | LessOrEqual | GreaterThan | GreaterOrEqual
            ),
            "date" => matches!(
                filter.operator,
                Equals
                    | NotEquals
                    | Before
                    | After
                    | OnOrBefore
                    | OnOrAfter
                    | InLastDays
                    | InNextDays
                    | LessThan
                    | LessOrEqual
                    | GreaterThan
                    | GreaterOrEqual
            ),
            _ => false,
        };
        if !allowed {
            return Err(rejected("view_operator"));
        }
        if matches!(kind, "number" | "checkbox") && filter.values.len() != 1 {
            return Err(rejected("view_single_value"));
        }
        if matches!(
            kind,
            "text" | "extract_info" | "link" | "location" | "country"
        ) && matches!(filter.operator, Contains | NotContains)
            && filter.values.len() != 1
        {
            return Err(rejected("view_text_contains"));
        }
        if kind == "number" && crate::store::exact_number(&filter.values[0]).is_none() {
            return Err(rejected("view_number"));
        }
        if kind == "checkbox"
            && !matches!(
                filter.values[0].to_ascii_lowercase().as_str(),
                "true" | "false"
            )
        {
            return Err(rejected("view_checkbox"));
        }
        if kind == "date" {
            if matches!(
                filter.relative_date,
                Some(
                    ViewRelativeDate::ThisWeek
                        | ViewRelativeDate::LastWeek
                        | ViewRelativeDate::NextWeek
                )
            ) && !matches!(filter.operator, Equals | NotEquals)
            {
                return Err(rejected("view_week_preset"));
            }
            if matches!(filter.operator, InLastDays | InNextDays) {
                if filter.relative_date.is_some()
                    || filter.values.len() != 1
                    || filter.values[0]
                        .trim()
                        .parse::<i32>()
                        .ok()
                        .is_none_or(|days| !(0..=36500).contains(&days))
                {
                    return Err(rejected("view_date_window"));
                }
            } else if filter.relative_date.is_none()
                && (filter.values.len() != 1 || !crate::store::valid_date(&filter.values[0]))
            {
                return Err(rejected("view_date"));
            }
        }
        if matches!(kind, "status" | "dropdown")
            && filter.values.iter().any(|id| {
                !schema.columns[&filter.column_id]
                    .labels
                    .iter()
                    .any(|label| &label.id == id)
            })
        {
            return Err(rejected("view_label"));
        }
        if kind == "people"
            && filter
                .values
                .iter()
                .any(|id| !schema.people.iter().any(|person| &person.id == id))
        {
            return Err(rejected("view_people"));
        }
    }
    if let Some(column) = settings.group_by_column_id
        && schema.kind(&column.to_string())? != "status"
    {
        return Err(rejected("view_group_by"));
    }
    if let Some(column) = settings.location_column_id
        && schema.kind(&column.to_string())? != "location"
    {
        return Err(rejected("view_location"));
    }
    if let Some(column) = settings.status_column_id
        && schema.kind(&column.to_string())? != "status"
    {
        return Err(rejected("view_kanban"));
    }
    for column in [settings.date_column_id, settings.end_date_column_id]
        .into_iter()
        .flatten()
    {
        if schema.kind(&column.to_string())? != "date" {
            return Err(rejected("view_date_column"));
        }
    }
    if settings.end_date_column_id.is_some() && settings.date_column_id.is_none() {
        return Err(rejected("view_end_date"));
    }
    if settings.group_by_column_id.is_none() {
        identities(&settings.collapsed_group_ids, true)?;
    } else {
        if settings.collapsed_group_ids.len() > 500
            || settings
                .collapsed_group_ids
                .iter()
                .collect::<HashSet<_>>()
                .len()
                != settings.collapsed_group_ids.len()
        {
            return Err(rejected("view_collapsed_unique"));
        }
        if settings.collapsed_group_ids.iter().any(|id| {
            !schema.groups.contains_key(id)
                && !(id.starts_with("$status:")
                    && id.len() == 72
                    && id[8..].bytes().all(|byte| byte.is_ascii_hexdigit()))
        }) {
            return Err(rejected("view_collapsed_groups"));
        }
    }
    if settings.column_widths.len() > 100
        || settings
            .column_widths
            .iter()
            .map(|width| &width.column_id)
            .collect::<HashSet<_>>()
            .len()
            != settings.column_widths.len()
    {
        return Err(rejected("view_widths"));
    }
    for width in &settings.column_widths {
        schema.kind(&width.column_id)?;
        if !(60..=1200).contains(&width.width) {
            return Err(rejected("view_width"));
        }
    }
    for sort in &settings.sorts {
        match schema.kind(&sort.column_id)? {
            "mirror" => return Err(rejected("view_sort_mirror")),
            "button" => return Err(rejected("view_sort_button")),
            "formula" => return Err(rejected("view_sort_formula")),
            "files" | "doc" => return Err(rejected("view_sort_files")),
            _ => {}
        }
    }
    Ok(())
}

pub fn view_principals(
    db: &mut impl GenericClient,
    board: BoardId,
    _actor: Uuid,
    retained: &[String],
) -> Result<Vec<ViewPrincipal>, ViewError> {
    if retained.len() > 10_000 || retained.iter().any(|id| id.encode_utf16().count() > 1000) {
        return Err(rejected("view_principals"));
    }
    let mut result = Vec::new();
    for row in db
        .query(
            "SELECT a.id::text,a.username,a.active AND a.role IN ('owner','member'),p.avatar_data_url
             FROM accounts a LEFT JOIN personal_profiles p ON p.account_id=a.id
             ORDER BY lower(a.username),a.id",
            &[],
        )
        .map_err(ViewError::Database)?
    {
        let name: String = row.get(1);
        result.push(ViewPrincipal {
            id: row.get(0),
            name: name.clone(),
            label: name,
            kind: "Local".into(),
            eligible: row.get(2),
            avatar_data_url: row.get(3),
        });
    }
    for row in db.query("WITH choices AS (SELECT id,name,deleted,avatar,row_number() OVER(ORDER BY deleted,name,id) AS rank FROM teams) SELECT id::text,name,NOT deleted,avatar FROM choices t WHERE (NOT deleted AND rank<=1000) OR ('team:'||id::text)=ANY($2) OR EXISTS(SELECT 1 FROM item_cells v WHERE v.board_id=$1 AND ('team:'||t.id::text)=ANY(v.people)) OR EXISTS(SELECT 1 FROM saved_views v WHERE v.board_id=$1 AND strpos(coalesce(v.settings::text,''),'team:'||t.id::text)>0) ORDER BY name,id", &[&board.as_uuid(),&retained]).map_err(ViewError::Database)? {
        let name:String=row.get(1);
        result.push(ViewPrincipal { id:format!("team:{}",row.get::<_,String>(0)),name:name.clone(),label:name,kind:"Team".into(),eligible:row.get(2),avatar_data_url:row.get(3) });
    }
    Ok(result)
}

pub(super) struct Query<'a> {
    schema: &'a Schema,
    actor: Uuid,
    parameters: Vec<Box<dyn ToSql + Sync>>,
    pub(super) issues: Vec<String>,
    pub(super) time_dependent: bool,
}

impl<'a> Query<'a> {
    fn item_date(&mut self, column: Option<Uuid>, end: bool) -> String {
        let Some(column) = column else {
            return "NULL::text".into();
        };
        let timeline = self
            .schema
            .columns
            .get(&column.to_string())
            .is_some_and(|column| column.kind == "timeline");
        let field = if timeline {
            if end {
                "timeline_end"
            } else {
                "timeline_start"
            }
        } else {
            "date_value"
        };
        let column = self.parameter(column);
        format!(
            "(SELECT v.{field}::text FROM item_cells v WHERE v.board_id=i.board_id AND v.item_id=i.id AND v.column_id={column})"
        )
    }
    fn status_bucket(&mut self, id: Uuid) -> String {
        let (value, _) = self.scalar(&id.to_string());
        let column = self.parameter(id);
        format!(
            "CASE WHEN {value}='empty' OR EXISTS(SELECT 1 FROM status_labels label WHERE label.column_id={column} AND label.key={value} AND label.label='') THEN '' ELSE COALESCE({value},'') END"
        )
    }

    pub(super) fn order(&mut self, settings: &ViewSettings) -> String {
        let mut parts = Vec::new();
        for sort in &settings.sorts {
            let (mut value, kind) = self.scalar(&sort.column_id);
            if kind == "status" {
                let column =
                    self.parameter(Uuid::parse_str(&sort.column_id).expect("status identity"));
                let field = if sort.status_sort == ViewStatusSort::Alphabetical {
                    "lower(label.label)"
                } else {
                    "label.position::text"
                };
                value = format!(
                    "(SELECT {field} FROM status_labels label WHERE label.column_id={column} AND label.key={value} AND label.label<>'')"
                );
                if sort.status_sort == ViewStatusSort::LabelOrder {
                    value.push_str("::bigint");
                }
            } else if kind == "people" {
                let ids = self.parameter(
                    self.schema
                        .people
                        .iter()
                        .map(|person| person.id.clone())
                        .collect::<Vec<_>>(),
                );
                let names = self.parameter(
                    self.schema
                        .people
                        .iter()
                        .map(|person| person.name.clone())
                        .collect::<Vec<_>>(),
                );
                value = format!(
                    "NULLIF(ARRAY(SELECT lower(COALESCE(principal.name,person)) FROM unnest({value}) person LEFT JOIN unnest({ids}::text[],{names}::text[]) principal(id,name) ON principal.id=person ORDER BY 1),'{{}}'::text[])"
                );
            } else if matches!(
                kind.as_str(),
                "dropdown" | "tags" | "connect_boards" | "dependency"
            ) {
                value = format!(
                    "(SELECT string_agg(member,'|' ORDER BY member) FROM unnest({value}) member)"
                );
            } else if matches!(
                kind.as_str(),
                "text" | "extract_info" | "link" | "location" | "country"
            ) {
                value = format!("lower({value})");
            } else if kind == "date"
                && self
                    .schema
                    .columns
                    .get(&sort.column_id)
                    .is_some_and(|column| column.kind == "date")
            {
                let column =
                    self.parameter(Uuid::parse_str(&sort.column_id).expect("date identity"));
                value = format!(
                    "({value} + COALESCE((SELECT v.time_value FROM item_cells v WHERE v.board_id=i.board_id AND v.item_id=i.id AND v.column_id={column}),TIME '00:00:00'))"
                );
            }
            parts.push(format!(
                "{value} {} NULLS LAST",
                if sort.direction == ViewSortDirection::Desc {
                    "DESC"
                } else {
                    "ASC"
                }
            ));
        }
        parts.extend([
            "i.position ASC NULLS LAST".into(),
            "i.created_at ASC".into(),
            "i.id ASC".into(),
        ]);
        parts.join(",")
    }

    pub(super) fn new(schema: &'a Schema, actor: Uuid) -> Self {
        Self {
            schema,
            actor,
            parameters: Vec::new(),
            issues: Vec::new(),
            time_dependent: false,
        }
    }
    fn parameter<T: ToSql + Sync + 'static>(&mut self, value: T) -> String {
        self.parameters.push(Box::new(value));
        format!("${}", self.parameters.len())
    }
    fn parameters(&self) -> Vec<&(dyn ToSql + Sync)> {
        self.parameters.iter().map(|value| value.as_ref()).collect()
    }
    fn issue(&mut self, message: String) {
        if !self.issues.contains(&message) {
            self.issues.push(message);
        }
    }
    pub(super) fn column(&mut self, id: &str) -> Option<Column> {
        let column = self.schema.columns.get(id).cloned();
        if column.as_ref().is_none_or(|column| !column.active) {
            self.issue(format!(
                "Column {} is unavailable. Restore it or update the view.",
                column.as_ref().map_or(id, |column| column.name.as_str())
            ));
        }
        column.filter(|column| column.active)
    }
    fn scalar(&mut self, id: &str) -> (String, String) {
        if id == "$name" {
            return ("i.title".into(), "text".into());
        }
        if id == "$group" {
            return ("i.group_id::text".into(), "text".into());
        }
        let Some(column) = self.column(id) else {
            return ("NULL::text".into(), "text".into());
        };
        let parameter = if matches!(
            column.kind.as_str(),
            "item_id"
                | "creation_log"
                | "last_updated"
                | "auto_number"
                | "mirror"
                | "button"
                | "formula"
                | "files"
                | "doc"
        ) {
            String::new()
        } else {
            self.parameter(Uuid::parse_str(id).expect("stored column identity"))
        };
        let kind = query_kind(&column.kind).to_owned();
        let value=match column.kind.as_str() {
            "item_id"=>"COALESCE(NULLIF(i.source_id,''),i.id::text)".into(),
            "creation_log"=>"i.created_at".into(),
            "last_updated"=>"GREATEST(i.created_at,(SELECT max(a.occurred_at) FROM item_activity a WHERE a.board_id=i.board_id AND a.item_id=i.id AND a.field<>''))".into(),
            "time_tracking"=>{
                self.time_dependent = true;
                format!("(SELECT sum(EXTRACT(EPOCH FROM(COALESCE(t.ended_at,CURRENT_TIMESTAMP)-t.started_at))) FROM time_tracking_sessions t WHERE t.board_id=i.board_id AND t.item_id=i.id AND t.column_id={parameter})")
            },
            "progress_tracking"=>format!("(SELECT ({})::numeric/100.0 FROM board_columns c WHERE c.board_id=i.board_id AND c.id={parameter})",crate::store::PROGRESS_VALUE),
            "auto_number"=>{
                let partition=if column.across_board {"v.parent_item_id"} else {"v.group_id,v.parent_item_id"};
                let order=if column.across_board {"g.position,g.id,v.position,v.created_at,v.id"} else {"v.position,v.created_at,v.id"};
                let number=if column.descending {"n.total+1-n.rank"} else {"n.rank"};
                format!("(SELECT CASE WHEN n.board_size<=20000 THEN {number}::numeric END FROM(SELECT v.id,row_number() OVER(PARTITION BY {partition} ORDER BY {order}) AS rank,count(*) OVER(PARTITION BY {partition}) AS total,count(*) OVER(PARTITION BY v.parent_item_id) AS board_size FROM board_items v JOIN board_groups g ON g.board_id=v.board_id AND g.id=v.group_id AND g.active WHERE v.board_id=i.board_id AND v.state=0 AND(v.parent_item_id IS NULL OR EXISTS(SELECT 1 FROM board_items p WHERE p.id=v.parent_item_id AND p.state=0))) n WHERE n.id=i.id)")
            }
            "connect_boards"|"dependency"=>format!("ARRAY(SELECT n.target_item_id::text FROM item_connections n WHERE n.board_id=i.board_id AND n.item_id=i.id AND n.column_id={parameter} UNION SELECT v.text_value FROM item_cells v WHERE v.board_id=i.board_id AND v.item_id=i.id AND v.column_id={parameter} AND nullif(btrim(v.text_value),'') IS NOT NULL AND NOT EXISTS(SELECT 1 FROM item_connection_overrides o WHERE o.board_id=i.board_id AND o.item_id=i.id AND o.column_id={parameter}))"),
            "mirror"|"button"|"formula"|"files"|"doc"=>{
                self.issue(match column.kind.as_str(){"mirror"=>"Mirror values use the viewer's connected-board access and cannot be filtered, sorted or charted.","button"=>"Buttons run automations and have no item value.","formula"=>"Formula filters, sorting and chart axes are unavailable in the supported numeric subset. Choose a stored numeric column.",_=>"Files and document filters, sorting and chart axes are unavailable. Choose a stored text or numeric column."}.into());
                "NULL::text".into()
            }
            raw=>{
                let payload=match raw {"number"|"rating"=>"number_value","checkbox"=>"checked_value","date"|"week"=>"date_value","timeline"=>"timeline_start","status"=>"value","people"|"vote"=>"people","dropdown"|"tags"=>"label_ids","link"=>"link_url","location"=>"location_address","country"=>"link_text",_=>"text_value"};
                let scalar=format!("(SELECT v.{payload} FROM item_cells v WHERE v.board_id=i.board_id AND v.item_id=i.id AND v.column_id={parameter})");
                if raw=="vote" { format!("COALESCE(cardinality({scalar}),0)") }
                else if matches!(raw,"people"|"dropdown"|"tags") { format!("COALESCE({scalar},'{{}}'::text[])") } else { scalar }
            }
        };
        (value, kind)
    }
    fn empty(&mut self, value: &str, kind: &str, column: &str) -> String {
        match kind {
            "people" | "dropdown" | "tags" | "connect_boards" | "dependency" => {
                format!("cardinality({value})=0")
            }
            "text" | "extract_info" | "link" | "location" | "country" => {
                format!("({value} IS NULL OR {value}='')")
            }
            "status" => {
                let id = self.parameter(Uuid::parse_str(column).expect("status identity"));
                format!(
                    "({value} IS NULL OR EXISTS(SELECT 1 FROM status_labels blank WHERE blank.column_id={id} AND blank.key={value} AND blank.label=''))"
                )
            }
            _ => format!("{value} IS NULL"),
        }
    }
    fn filter(&mut self, filter: &ViewFilter) -> String {
        use ViewFilterOperator::*;
        let (mut value, kind) = self.scalar(&filter.column_id);
        if self
            .schema
            .columns
            .get(&filter.column_id)
            .is_some_and(|column| matches!(column.kind.as_str(), "creation_log" | "last_updated"))
        {
            value = format!("({value} AT TIME ZONE 'Australia/Brisbane')::date");
        }
        if !self.issues.is_empty() {
            return "FALSE".into();
        }
        if matches!(filter.operator, IsEmpty | IsNotEmpty) {
            let empty = self.empty(&value, &kind, &filter.column_id);
            return if filter.operator == IsEmpty {
                empty
            } else {
                format!("NOT({empty})")
            };
        }
        let negative = matches!(filter.operator, NotEquals | NotContains);
        if matches!(
            kind.as_str(),
            "people" | "dropdown" | "tags" | "connect_boards" | "dependency"
        ) {
            let comparison = if filter.operator == ContainsAll {
                "@>"
            } else {
                "&&"
            };
            let mut expression = if filter.operator == ContainsAll || !filter.values.is_empty() {
                let values = self.parameter(filter.values.clone());
                format!("{value} {comparison} {values}::text[]")
            } else {
                "FALSE".to_owned()
            };
            if filter.current_user && kind == "people" {
                let actor = self.parameter(self.actor);
                let me = format!(
                    "{value} && (ARRAY[{actor}::uuid::text]||ARRAY(SELECT 'team:'||t.id::text FROM teams t JOIN team_members m ON m.team_id=t.id WHERE NOT t.deleted AND m.account_id={actor}))"
                );
                expression = if filter.operator == ContainsAll {
                    format!("({expression}) AND({me})")
                } else if filter.values.is_empty() {
                    me
                } else {
                    format!("({expression}) OR({me})")
                };
            }
            return if negative {
                format!("NOT({expression})")
            } else {
                format!("({expression})")
            };
        }
        if kind == "date" {
            return self.date_filter(&value, filter);
        }
        if kind == "number" {
            let parameter = self.parameter(filter.values[0].clone());
            return comparison(
                &value,
                filter.operator,
                &format!("{parameter}::text::numeric"),
            );
        }
        if kind == "checkbox" {
            let parameter = self.parameter(filter.values[0].eq_ignore_ascii_case("true"));
            return comparison(&value, filter.operator, &parameter);
        }
        if kind == "status" || filter.column_id == "$group" {
            let parameter = self.parameter(filter.values.clone());
            let expression = format!("{value}=ANY({parameter}::text[])");
            return if negative {
                let empty = self.empty(&value, &kind, &filter.column_id);
                format!("({empty} OR NOT({expression}))")
            } else {
                expression
            };
        }
        if matches!(filter.operator, Contains | NotContains) {
            let parameter = self.parameter(filter.values[0].to_lowercase());
            let expression = format!("strpos(lower(COALESCE({value},'')),{parameter})>0");
            return if negative {
                format!("NOT({expression})")
            } else {
                expression
            };
        }
        let parameter = self.parameter(
            filter
                .values
                .iter()
                .map(|value| value.to_lowercase())
                .collect::<Vec<_>>(),
        );
        let expression = format!("lower({value})=ANY({parameter}::text[])");
        if negative {
            let empty = self.empty(&value, &kind, &filter.column_id);
            format!("({empty} OR NOT({expression}))")
        } else {
            expression
        }
    }
    fn date_filter(&mut self, value: &str, filter: &ViewFilter) -> String {
        use ViewFilterOperator::*;
        let today = "(CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane')::date";
        if matches!(filter.operator, InLastDays | InNextDays) {
            let days = self.parameter(
                filter.values[0]
                    .trim()
                    .parse::<i32>()
                    .expect("validated days"),
            );
            return if filter.operator == InLastDays {
                format!("{value} BETWEEN({today}-{days}::int) AND {today}")
            } else {
                format!("{value} BETWEEN {today} AND({today}+{days}::int)")
            };
        }
        let date = match filter.relative_date {
            Some(ViewRelativeDate::Today) => today.into(),
            Some(ViewRelativeDate::Yesterday) => format!("({today}-1)"),
            Some(ViewRelativeDate::Tomorrow) => format!("({today}+1)"),
            Some(
                ViewRelativeDate::ThisWeek
                | ViewRelativeDate::LastWeek
                | ViewRelativeDate::NextWeek,
            ) => {
                let offset = match filter.relative_date {
                    Some(ViewRelativeDate::LastWeek) => -7,
                    Some(ViewRelativeDate::NextWeek) => 7,
                    _ => 0,
                };
                let monday = format!("({today}-(EXTRACT(ISODOW FROM {today})::int-1)+({offset}))");
                let expression = format!("{value} BETWEEN {monday} AND({monday}+6)");
                return if filter.operator == NotEquals {
                    format!("({value} IS NULL OR NOT({expression}))")
                } else {
                    expression
                };
            }
            None => format!("{}::text::date", self.parameter(filter.values[0].clone())),
        };
        comparison(value, filter.operator, &date)
    }
    fn filters(&mut self, filters: &[ViewFilter], mode: ViewFilterMode) -> Option<String> {
        if filters.is_empty() {
            return None;
        }
        Some(format!(
            "({})",
            filters
                .iter()
                .map(|filter| self.filter(filter))
                .collect::<Vec<_>>()
                .join(if mode == ViewFilterMode::All {
                    " AND "
                } else {
                    " OR "
                })
        ))
    }
    fn group(&mut self, group: &ViewFilterGroup) -> String {
        let mut predicates = group
            .filters
            .iter()
            .map(|filter| self.filter(filter))
            .collect::<Vec<_>>();
        predicates.extend(group.groups.iter().map(|child| self.group(child)));
        format!(
            "({})",
            predicates.join(if group.mode == ViewFilterMode::All {
                " AND "
            } else {
                " OR "
            })
        )
    }
    pub(super) fn where_clause(&mut self, board: BoardId, settings: &ViewSettings) -> String {
        self.where_with_subitems(board, settings, false)
    }
    fn where_with_subitems(
        &mut self,
        board: BoardId,
        settings: &ViewSettings,
        include_subitems: bool,
    ) -> String {
        self.item_predicate(board, settings, include_subitems, false)
    }
    fn item_predicate(
        &mut self,
        board: BoardId,
        settings: &ViewSettings,
        include_subitems: bool,
        include_inactive: bool,
    ) -> String {
        let board = self.parameter(board.as_uuid());
        let state = if include_inactive {
            "TRUE"
        } else {
            "i.state=0"
        };
        let mut clauses=vec![format!("i.board_id={board}"),state.into(),"EXISTS(SELECT 1 FROM board_groups g WHERE g.board_id=i.board_id AND g.id=i.group_id AND g.active AND NOT g.deleted)".into()];
        clauses.push(if include_subitems {
            "(i.parent_item_id IS NULL OR EXISTS(SELECT 1 FROM board_items parent WHERE parent.board_id=i.board_id AND parent.id=i.parent_item_id AND parent.state=0))".into()
        } else { "i.parent_item_id IS NULL".into() });
        if !settings.group_ids.is_empty() {
            for id in &settings.group_ids {
                if self.schema.groups.get(id).is_none_or(|(_, active)| !active) {
                    self.issue(format!(
                        "Group {id} is unavailable. Restore it or update the view."
                    ));
                }
            }
            let groups = self.parameter(settings.group_ids.clone());
            clauses.push(format!("i.group_id=ANY({groups}::text[])"));
        }
        if let Some(filters) = self.filters(&settings.filters, settings.filter_mode) {
            clauses.push(filters);
        }
        if let Some(group) = &settings.filter_group {
            clauses.push(self.group(group));
        }
        if !settings.search.trim().is_empty() {
            let search = self.parameter(settings.search.trim().to_lowercase());
            clauses.push(format!("(strpos(lower(i.title),{search})>0 OR EXISTS(SELECT 1 FROM item_cells v JOIN board_columns c ON c.id=v.column_id AND c.kind='tags' AND c.state=0 CROSS JOIN LATERAL unnest(v.label_ids) tag WHERE v.board_id=i.board_id AND v.item_id=i.id AND strpos(lower('#'||tag),{search})>0))"));
        }
        if let Some(id) = settings.group_by_column_id {
            let id = id.to_string();
            self.column(&id);
            if self
                .schema
                .columns
                .get(&id)
                .is_none_or(|column| column.kind != "status")
            {
                self.issue("Status grouping requires a Status column. Update the view.".into());
            }
        }
        if let Some(id) = settings.location_column_id {
            let id = id.to_string();
            self.column(&id);
            if self
                .schema
                .columns
                .get(&id)
                .is_none_or(|column| column.kind != "location")
            {
                self.issue(
                    "The map's Location column is unavailable or changed kind. Update the view."
                        .into(),
                );
            }
        }
        if let Some(id) = settings.status_column_id {
            let id = id.to_string();
            self.column(&id);
            if self
                .schema
                .columns
                .get(&id)
                .is_none_or(|column| column.kind != "status")
            {
                self.issue("The view's status column is unavailable or no longer a Status column. Update the view.".into());
            }
        }
        for id in [settings.date_column_id, settings.end_date_column_id]
            .into_iter()
            .flatten()
        {
            let id = id.to_string();
            self.column(&id);
            if self
                .schema.columns.get(&id)
                .is_none_or(|column| if column.active {query_kind(&column.kind)} else {column.kind.as_str()} != "date")
            {
                self.issue("The view's date column is unavailable or no longer a Date or Timeline column. Update the view.".into());
            }
        }
        clauses
            .into_iter()
            .map(|clause| format!("({clause})"))
            .collect::<Vec<_>>()
            .join(" AND ")
    }
}

pub(super) fn visual_report(
    db: &mut impl GenericClient,
    board: BoardId,
    actor: Uuid,
    saved: SavedView,
    settings: &ViewSettings,
    preview: bool,
    context: VisualContext,
) -> Result<VisualReport, ViewError> {
    let filters = leaves(settings)?;
    let retained = filters
        .iter()
        .flat_map(|filter| filter.values.iter().cloned())
        .collect::<Vec<_>>();
    let schema = Schema::read(db, board, actor, &retained)?;
    if preview {
        validate_schema(&schema, settings, &filters, false)?;
    }
    let mut query = Query::new(&schema, actor);
    let predicate = query.where_clause(board, settings);
    let predicate_parameters = query.parameters.len();
    let order = query.order(settings);
    let kanban = saved.kind == "kanban";
    if kanban
        && (settings.status_column_id.is_none()
            || settings.group_by_column_id != settings.status_column_id)
    {
        query.issue("Choose a Status column and use the same column for Kanban grouping.".into());
    }
    if !kanban && settings.date_column_id.is_none() {
        query.issue("Choose a Date or Timeline column to configure this view.".into());
    }
    let mut report = VisualReport {
        board_id: board.as_uuid(),
        view_id: saved.id,
        view_revision: saved.revision,
        saved_view: saved,
        board_revision: db
            .query_one(
                "SELECT revision FROM boards WHERE id=$1",
                &[&board.as_uuid()],
            )
            .map_err(ViewError::Database)?
            .get(0),
        matched_items: 0,
        lanes: Vec::new(),
        cards: Vec::new(),
        people_column_id: None,
        people_column_name: None,
        issues: query.issues.clone(),
        today: context.today,
        time_zone: context.time_zone,
        week_start: context.week_start,
    };
    if !report.issues.is_empty() {
        return Ok(report);
    }
    let total: i64 = db
        .query_one(
            &format!("SELECT count(*) FROM board_items i WHERE {predicate}"),
            &query.parameters()[..predicate_parameters],
        )
        .map_err(ViewError::Database)?
        .get(0);
    report.matched_items = total as usize;
    if total > 50_000 {
        let digits = total.to_string();
        let mut formatted = String::new();
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index) % 3 == 0 {
                formatted.push(',');
            }
            formatted.push(digit);
        }
        report.issues.push(format!(
            "This view has {formatted} matching items. Apply filters to show at most 50,000 items."
        ));
        return Ok(report);
    }
    if let Some(person)=db.query_opt("SELECT id,title FROM board_columns WHERE board_id=$1 AND state=0 AND kind='people' AND NOT(id::text=ANY($2::text[])) ORDER BY position,id LIMIT 1",&[&board.as_uuid(),&settings.hidden_column_ids]).map_err(ViewError::Database)? {
        report.people_column_id=Some(person.get(0));
        report.people_column_name=Some(person.get(1));
    }
    let bucket = settings
        .status_column_id
        .map_or_else(|| "''::text".into(), |status| query.status_bucket(status));
    let start = query.item_date(settings.date_column_id, false);
    let timeline = settings
        .date_column_id
        .and_then(|id| schema.columns.get(&id.to_string()))
        .is_some_and(|column| column.kind == "timeline");
    let end = query.item_date(
        if timeline {
            settings.date_column_id
        } else {
            settings.end_date_column_id
        },
        timeline,
    );
    let people = if let Some(person) = report.people_column_id {
        let person = query.parameter(person);
        format!(
            "COALESCE((SELECT v.people FROM item_cells v WHERE v.board_id=i.board_id AND v.item_id=i.id AND v.column_id={person}),'{{}}'::text[])"
        )
    } else {
        "'{}'::text[]".into()
    };
    let rows=db.query(&format!("SELECT i.id,i.title,i.revision,i.group_id,{bucket},{people},{start},{end},COALESCE((SELECT g.colour FROM board_groups g WHERE g.board_id=i.board_id AND g.id=i.group_id),'#579bfc') FROM board_items i WHERE {predicate} ORDER BY {order} LIMIT 50001"),&query.parameters()).map_err(ViewError::Database)?;
    let mut counts = BTreeMap::<String, usize>::new();
    for row in rows {
        let status: String = row.get(4);
        *counts.entry(status.clone()).or_default() += 1;
        let color = settings
            .status_column_id
            .and_then(|column| schema.columns.get(&column.to_string()))
            .and_then(|column| {
                column
                    .labels
                    .iter()
                    .find(|label| label.id == status && !status.is_empty())
            })
            .map_or_else(|| row.get(8), |label| label.color.clone());
        report.cards.push(VisualItem {
            id: row.get(0),
            name: row.get(1),
            revision: row.get(2),
            group_id: row.get(3),
            status_label_id: if status.is_empty() {
                None
            } else {
                Some(status)
            },
            people: row.get(5),
            start_date: row.get(6),
            end_date: row.get(7),
            color,
        });
    }
    if !kanban {
        return Ok(report);
    }
    let status = settings.status_column_id.expect("validated status");
    let column = &schema.columns[&status.to_string()];
    let mut labels = column
        .labels
        .iter()
        .filter(|label| label.active && !label.name.is_empty() && label.id != "empty")
        .collect::<Vec<_>>();
    labels.sort_by_key(|label| (label.position, label.id.clone()));
    let mut keys = labels
        .iter()
        .map(|label| label.id.clone())
        .collect::<Vec<_>>();
    keys.extend(
        counts
            .keys()
            .filter(|key| !key.is_empty() && !labels.iter().any(|label| &label.id == *key))
            .cloned(),
    );
    keys.push(String::new());
    for key in keys {
        let label = column
            .labels
            .iter()
            .find(|label| label.id == if key.is_empty() { "empty" } else { &key });
        report.lanes.push(KanbanLane {
            name: if key.is_empty() {
                "Blank".into()
            } else {
                label.map_or_else(|| key.clone(), |label| label.name.clone())
            },
            color: label.map_or_else(|| "#c4c4c4".into(), |label| label.color.clone()),
            total: counts.get(&key).copied().unwrap_or(0),
            id: key,
        });
    }
    if settings.group_by_status_sort == ViewStatusSort::Alphabetical {
        report.lanes.sort_by_key(|lane| lane.name.to_lowercase());
    }
    if settings.group_by_direction == ViewSortDirection::Desc {
        report.lanes.reverse();
    }
    Ok(report)
}

fn comparison(value: &str, operator: ViewFilterOperator, parameter: &str) -> String {
    use ViewFilterOperator::*;
    let operation = match operator {
        Equals => "=",
        NotEquals => "<>",
        LessThan | Before => "<",
        LessOrEqual | OnOrBefore => "<=",
        GreaterThan | After => ">",
        GreaterOrEqual | OnOrAfter => ">=",
        _ => unreachable!("validated comparison"),
    };
    if operator == NotEquals {
        format!("({value} IS NULL OR {value}{operation}{parameter})")
    } else {
        format!("{value}{operation}{parameter}")
    }
}

pub(super) fn map_report(
    db: &mut impl GenericClient,
    board: BoardId,
    actor: Uuid,
    view: Uuid,
    revision: i64,
    settings: &ViewSettings,
    preview: bool,
) -> Result<MapReport, ViewError> {
    let filters = leaves(settings)?;
    let retained = filters
        .iter()
        .flat_map(|filter| filter.values.iter().cloned())
        .collect::<Vec<_>>();
    let schema = Schema::read(db, board, actor, &retained)?;
    if preview {
        validate_schema(&schema, settings, &filters, false)?;
    }
    let mut query = Query::new(&schema, actor);
    let predicate = query.where_clause(board, settings);
    let location = settings
        .location_column_id
        .and_then(|id| schema.columns.get(&id.to_string()));
    if location.is_none_or(|column| column.kind != "location") {
        query.issue(
            "Choose an available Location column with stored coordinates to configure this map."
                .into(),
        );
    }
    let evaluated_at = db
        .query_one(
            "SELECT to_char(CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane','HH24:MI')",
            &[],
        )
        .map_err(ViewError::Database)?
        .get(0);
    let mut report = MapReport {
        board_id: board.as_uuid(),
        view_id: view,
        view_revision: revision,
        matched_items: 0,
        points: Vec::new(),
        issues: query.issues.clone(),
        evaluated_at,
        time_zone: "Australia/Brisbane".into(),
    };
    if !report.issues.is_empty() {
        return Ok(report);
    }
    let (matched, points, issues) = map_points(
        db,
        &mut query,
        &predicate,
        settings.location_column_id.expect("validated location"),
        None,
    )?;
    report.matched_items = matched;
    report.points = points;
    report.issues.extend(issues);
    Ok(report)
}

fn map_points(
    db: &mut impl GenericClient,
    query: &mut Query<'_>,
    predicate: &str,
    column: Uuid,
    note: Option<&str>,
) -> Result<(usize, Vec<MapPoint>, Vec<String>), ViewError> {
    let count = db
        .query_one(
            &format!("SELECT count(*) FROM board_items i WHERE {predicate}"),
            &query.parameters(),
        )
        .map_err(ViewError::Database)?;
    let matched = count.get::<_, i64>(0) as usize;
    let column = query.parameter(column);
    let rows=db.query(&format!("SELECT i.id,i.title,v.location_address,v.location_latitude,v.location_longitude FROM board_items i JOIN item_cells v ON v.board_id=i.board_id AND v.item_id=i.id AND v.column_id={column} WHERE {predicate} AND v.location_latitude IS NOT NULL AND v.location_longitude IS NOT NULL ORDER BY i.id LIMIT 10001"),&query.parameters()).map_err(ViewError::Database)?;
    if rows.len() > 10_000 {
        return Ok((matched, Vec::new(), vec!["This map has more than 10,000 locations. Add filters before displaying it; no partial map is shown.".into()]));
    }
    let mut invalid = 0;
    let mut points = Vec::new();
    for row in rows {
        let address = row.get::<_, Option<String>>(2).unwrap_or_default();
        let latitude: String = row.get(3);
        let longitude: String = row.get(4);
        if address.trim().is_empty()
            || !crate::store::valid_location_coordinate(&latitude, "90")
            || !crate::store::valid_location_coordinate(&longitude, "180")
        {
            invalid += 1;
            continue;
        }
        points.push(MapPoint {
            id: row.get(0),
            name: row.get(1),
            address,
            latitude,
            longitude,
        });
    }
    let mut issues = Vec::new();
    if let Some(note) = note.filter(|note| !note.trim().is_empty()) {
        issues.push(note.to_owned());
    }
    if invalid > 0 {
        issues.push(format!("{invalid} locations have invalid stored coordinates or no address and are omitted. Correct their Location cells to display them."));
    }
    Ok((matched, points, issues))
}

pub fn view_facets(
    db: &mut impl GenericClient,
    board: BoardId,
    actor: Uuid,
    input: ViewFacetsQuery,
) -> Result<ViewFacets, ViewError> {
    if input.column_ids.len() > 12
        || input.column_ids.iter().collect::<HashSet<_>>().len() != input.column_ids.len()
    {
        return Err(rejected("view_facets"));
    }
    let filters = leaves(&input.settings)?;
    let retained = filters
        .iter()
        .flat_map(|filter| filter.values.iter().cloned())
        .collect::<Vec<_>>();
    let schema = Schema::read(db, board, actor, &retained)?;
    validate_schema(&schema, &input.settings, &filters, false)?;
    let mut query = Query::new(&schema, actor);
    let predicate = query.where_clause(board, &input.settings);
    let mut facets = Vec::new();
    for id in &input.column_ids {
        let (mut value, kind) = query.scalar(id);
        let mut join = String::new();
        if matches!(
            kind.as_str(),
            "people" | "dropdown" | "tags" | "connect_boards" | "dependency"
        ) {
            if matches!(kind.as_str(), "connect_boards" | "dependency") {
                let column = Uuid::parse_str(id).map_err(|_| rejected("view_column"))?;
                let mut check = Query::new(&schema, actor);
                let matching = check.where_clause(board, &input.settings);
                let column = check.parameter(column);
                let unresolved = if check.issues.is_empty() {
                    db.query_one(&format!("SELECT EXISTS(SELECT 1 FROM board_items i JOIN item_cells v ON v.board_id=i.board_id AND v.item_id=i.id WHERE {matching} AND v.column_id={column} AND nullif(btrim(v.text_value),'') IS NOT NULL AND NOT EXISTS(SELECT 1 FROM item_connection_overrides o WHERE o.board_id=v.board_id AND o.item_id=v.item_id AND o.column_id=v.column_id))"), &check.parameters()).map_err(ViewError::Database)?.get::<_,bool>(0)
                } else {
                    false
                };
                if unresolved {
                    query.issue("Unresolved relationship identities are unavailable for these facets. Resolve the retained connections before filtering them.".into());
                }
            }
            join = format!(
                " CROSS JOIN LATERAL(SELECT DISTINCT member AS value FROM unnest(CASE WHEN cardinality({value})=0 THEN ARRAY['']::text[] ELSE {value} END) member) members"
            );
            value = "members.value".into();
        } else if kind == "status" {
            let column = query.parameter(Uuid::parse_str(id).expect("status identity"));
            value = format!(
                "CASE WHEN EXISTS(SELECT 1 FROM status_labels l WHERE l.column_id={column} AND l.key={value} AND l.label='') THEN NULL ELSE {value} END"
            );
        }
        let id_parameter = query.parameter(id.clone());
        let key = format!("COALESCE(({value})::text,'')");
        facets.push(format!("SELECT {id_parameter}::text AS column_id,{key} AS key,count(DISTINCT i.id)::bigint AS count FROM filtered i{join} GROUP BY {key}"));
    }
    if !query.issues.is_empty() {
        return Ok(ViewFacets {
            matched_items: 0,
            columns: Vec::new(),
            issues: query.issues,
        });
    }
    // Facet-only parameters are unused by the count statement; keep one CTE query.
    let facets_sql = if facets.is_empty() {
        "SELECT NULL::text AS column_id,NULL::text AS key,0::bigint AS count WHERE false".into()
    } else {
        facets.join(" UNION ALL ")
    };
    let sql = format!(
        "WITH filtered AS(SELECT i.* FROM board_items i WHERE {predicate}),grouped AS({facets_sql}),ranked AS(SELECT *,row_number() OVER(PARTITION BY column_id ORDER BY count DESC,key) AS rank,count(*) OVER(PARTITION BY column_id) AS value_count FROM grouped) SELECT (SELECT count(*) FROM filtered) AS matched,column_id,key,count,value_count FROM ranked WHERE rank<=100 UNION ALL SELECT (SELECT count(*) FROM filtered),NULL::text,NULL::text,0::bigint,0::bigint"
    );
    let rows = db
        .query(&sql, &query.parameters())
        .map_err(ViewError::Database)?;
    let mut result = ViewFacets {
        matched_items: rows.first().map_or(0, |row| row.get::<_, i64>(0) as usize),
        columns: Vec::new(),
        issues: Vec::new(),
    };
    for id in input.column_ids {
        let column = schema.columns.get(&id);
        let mut values = Vec::new();
        let mut has_more = false;
        for row in rows
            .iter()
            .filter(|row| row.get::<_, Option<String>>(1).as_deref() == Some(id.as_str()))
        {
            let key: String = row.get(2);
            let label =
                column.and_then(|column| column.labels.iter().find(|label| label.id == key));
            let name = if key.is_empty() {
                "(Empty)".into()
            } else if id == "$group" {
                schema
                    .groups
                    .get(&key)
                    .map_or_else(|| key.clone(), |(name, _)| name.clone())
            } else if column.is_some_and(|column| column.kind == "people") {
                schema
                    .people
                    .iter()
                    .find(|person| person.id == key)
                    .map_or_else(|| key.clone(), |person| person.name.clone())
            } else {
                label.map_or_else(|| key.clone(), |label| label.name.clone())
            };
            values.push(ViewFacetValue {
                value: key,
                label: name,
                count: row.get(3),
                color: Some(label.map_or("#579bfc", |label| label.color.as_str()).into()),
            });
            has_more |= row.get::<_, i64>(4) > 100;
        }
        if let Some(column) = column {
            if matches!(column.kind.as_str(), "status" | "dropdown") {
                for label in column
                    .labels
                    .iter()
                    .filter(|label| label.active && !label.name.is_empty())
                {
                    if !values.iter().any(|value| value.value == label.id) {
                        values.push(ViewFacetValue {
                            value: label.id.clone(),
                            label: label.name.clone(),
                            count: 0,
                            color: Some(label.color.clone()),
                        });
                    }
                }
                values.sort_by_key(|value| {
                    column
                        .labels
                        .iter()
                        .find(|label| label.id == value.value)
                        .map_or(i64::MAX, |label| label.position)
                });
            }
            if column.kind == "people" {
                for person in &schema.people {
                    if !values.iter().any(|value| value.value == person.id) {
                        values.push(ViewFacetValue {
                            value: person.id.clone(),
                            label: person.name.clone(),
                            count: 0,
                            color: Some("#579bfc".into()),
                        });
                    }
                }
            }
        }
        result.columns.push(ViewFacetColumn {
            column_id: id,
            values,
            has_more,
        });
    }
    Ok(result)
}
