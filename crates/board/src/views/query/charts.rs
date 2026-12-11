use super::*;

pub const CALCULATION_POLICY: &str = "Calculations cover the complete matching active board. Each distinct multi-value membership contributes once to each bucket/series. Count totals can exceed unique items. Numeric calculations exclude missing numbers, retain zero and negative values, and calculate the report total over all plotted memberships. Numeric Formula metrics reuse the cell formula engine; inapplicable or failed results are excluded with a warning. Formula calculations require at most 10,000 matching items and 250,000 dependency evaluations/input cells; larger results require narrower filters. Maps require at most 10,000 stored locations and never geocode addresses. Blank axes and subitems are excluded unless selected. Weeks run Monday–Sunday; other date buckets start on the first calendar day. All widgets share one Australia/Brisbane report date. Enabled subitems use their own values in the same board columns; separate subitem column mappings are not provided.";

pub(in crate::views) fn chart_report(
    db: &mut impl GenericClient,
    board: BoardId,
    actor: Uuid,
    saved: SavedView,
    settings: &ViewSettings,
    preview: bool,
) -> Result<ChartReport, ViewError> {
    let filters = leaves(settings)?;
    let mut retained = filters
        .iter()
        .flat_map(|filter| filter.values.clone())
        .collect::<Vec<_>>();
    for widget in &settings.chart_widgets {
        retained.extend(
            leaves(&widget.query_settings())?
                .into_iter()
                .flat_map(|filter| filter.values.clone()),
        );
    }
    let schema = Schema::read(db, board, actor, &retained)?;
    if preview {
        validate_schema(&schema, settings, &filters, false)?;
    }
    // PostgreSQL transaction time is fixed across the complete repeatable-read report.
    let context = db
        .query_one(
            "WITH report_clock AS (
             SELECT CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane' AS local_time,
                 EXTRACT(EPOCH FROM ((CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane')
                     - (CURRENT_TIMESTAMP AT TIME ZONE 'UTC')))::integer AS offset_seconds
         )
         SELECT revision,to_char(local_time,'YYYY-MM-DD\"T\"HH24:MI:SS.US')
             || CASE WHEN offset_seconds<0 THEN '-' ELSE '+' END
             || lpad((abs(offset_seconds)/3600)::text,2,'0')
             || ':' || lpad(((abs(offset_seconds)/60)%60)::text,2,'0'),
             (local_time::date - DATE '0001-01-01')::bigint
         FROM boards CROSS JOIN report_clock WHERE id=$1",
            &[&board.as_uuid()],
        )
        .map_err(ViewError::Database)?;
    let mut widgets = Vec::new();
    for definition in &settings.chart_widgets {
        widgets.push(widget(
            db,
            board,
            actor,
            &schema,
            settings,
            definition,
            context.get(2),
        )?);
    }
    Ok(ChartReport {
        board_id: board.as_uuid(),
        view_id: saved.id,
        view_revision: saved.revision,
        saved_view: saved,
        board_revision: context.get(0),
        evaluated_at: context.get(1),
        time_zone: "Australia/Brisbane".into(),
        policy: CALCULATION_POLICY.into(),
        widgets,
    })
}

fn empty(widget: &ChartWidgetDefinition, issues: Vec<String>) -> ChartWidgetResult {
    ChartWidgetResult {
        id: widget.id.clone(),
        name: widget.name.clone(),
        kind: widget.kind,
        total: 0.0,
        matched_items: 0,
        plotted_items: 0,
        series: Vec::new(),
        issues,
        map_points: (widget.kind == ChartWidgetKind::Map).then(Vec::new),
    }
}

fn axis(
    query: &mut Query<'_>,
    id: Option<&str>,
    alias: &str,
    include_empty: bool,
    joins: &mut Vec<String>,
) -> String {
    let Some(id) = id else {
        return "'items'::text".into();
    };
    let (mut value, kind) = query.scalar(id);
    if matches!(
        kind.as_str(),
        "people" | "dropdown" | "tags" | "connect_boards" | "dependency"
    ) {
        if include_empty {
            value =
                format!("CASE WHEN cardinality({value})=0 THEN ARRAY['']::text[] ELSE {value} END");
        }
        joins.push(format!("CROSS JOIN LATERAL(SELECT DISTINCT member AS value FROM unnest({value}) member) {alias}"));
        return format!("{alias}.value");
    }
    if kind == "status" {
        let column = query.parameter(Uuid::parse_str(id).expect("stored column identity"));
        value = format!(
            "CASE WHEN EXISTS(SELECT 1 FROM status_labels l WHERE l.column_id={column} AND l.key={value} AND l.label='') THEN NULL ELSE {value} END"
        );
    }
    format!("COALESCE({value}::text,'')")
}

fn widget(
    db: &mut impl GenericClient,
    board: BoardId,
    actor: Uuid,
    schema: &Schema,
    settings: &ViewSettings,
    widget: &ChartWidgetDefinition,
    today: i64,
) -> Result<ChartWidgetResult, ViewError> {
    let mut query = Query::new(schema, actor);
    let mut predicate = query.where_with_subitems(board, settings, widget.include_subitems);
    predicate.push_str(" AND ");
    predicate.push_str(&query.where_with_subitems(
        board,
        &widget.query_settings(),
        widget.include_subitems,
    ));
    let predicate_params = query.parameters.len();
    if widget.kind == ChartWidgetKind::Map {
        let location = widget
            .breakdown_column_id
            .as_ref()
            .and_then(|id| query.column(id));
        if location
            .as_ref()
            .is_none_or(|column| column.kind != "location")
        {
            query.issue("Choose an available Location column with stored coordinates to configure this map.".into());
        }
        if !query.issues.is_empty() {
            return Ok(empty(widget, query.issues));
        }
        let column = Uuid::parse_str(&location.expect("validated location").id)
            .expect("stored column identity");
        let (matched, points, issues) = map_points(
            db,
            &mut query,
            &predicate,
            column,
            widget.configuration_note.as_deref(),
        )?;
        let mut result = empty(widget, issues);
        result.total = points.len() as f64;
        result.matched_items = matched;
        result.plotted_items = points.len();
        result.map_points = Some(points);
        return Ok(result);
    }
    let mut joins = Vec::new();
    let mut key = if widget.kind == ChartWidgetKind::Number {
        "'items'::text".into()
    } else {
        axis(
            &mut query,
            widget.breakdown_column_id.as_deref(),
            "bucket_member",
            widget.include_empty,
            &mut joins,
        )
    };
    if widget.kind != ChartWidgetKind::Number {
        if let Some(date) = &widget.date_column_id {
            let (value, kind) = query.scalar(date);
            if kind != "date" {
                query.issue("The date axis must reference a Date or Timeline column.".into());
            }
            let bucket = match widget.date_bucket {
                ChartDateBucket::Day => "day",
                ChartDateBucket::Week => "week",
                ChartDateBucket::Month => "month",
                ChartDateBucket::Quarter => "quarter",
                ChartDateBucket::Year => "year",
            };
            key = format!("COALESCE(date_trunc('{bucket}',{value}::timestamp)::date::text,'')");
        }
    }
    let series = if widget.kind == ChartWidgetKind::Number {
        "'items'::text".into()
    } else {
        axis(
            &mut query,
            widget.stack_column_id.as_deref(),
            "series_member",
            widget.include_empty,
            &mut joins,
        )
    };
    let value_kind = widget
        .value_column_id
        .as_ref()
        .and_then(|id| query.column(id))
        .map(|column| query_kind(&column.kind).to_owned());
    if value_kind
        .as_ref()
        .is_some_and(|kind| !matches!(kind.as_str(), "number" | "formula"))
    {
        query.issue("Chart calculations require a Number or numeric Formula column.".into());
    }
    let mut measure = "1::numeric".to_owned();
    if widget.aggregation != ChartAggregationKind::Count {
        if let Some(id) = &widget.value_column_id {
            if value_kind.as_deref() == Some("number") {
                measure = query.scalar(id).0;
            }
        } else {
            query.issue(
                "Choose a Number or numeric Formula column to configure the chart calculation."
                    .into(),
            );
        }
    }
    if !query.issues.is_empty() {
        return Ok(empty(widget, query.issues));
    }
    let mut issues = Vec::new();
    if value_kind.as_deref() == Some("formula") && widget.aggregation != ChartAggregationKind::Count
    {
        let params = query.parameters();
        let ids = db
            .query(
                &format!(
                    "SELECT i.id FROM board_items i WHERE {predicate} ORDER BY i.id LIMIT 10001"
                ),
                &params[..predicate_params],
            )
            .map_err(ViewError::Database)?
            .into_iter()
            .map(|row| row.get::<_, Uuid>(0))
            .collect::<Vec<_>>();
        let values = match crate::store::chart_values(
            db,
            board,
            Uuid::parse_str(widget.value_column_id.as_deref().expect("formula column"))
                .expect("stored column identity"),
            &ids,
            today,
        ) {
            Ok(values) => values,
            Err(crate::store::ColumnError::Database(error)) => {
                return Err(ViewError::Database(error));
            }
            Err(crate::store::ColumnError::Formula(error)) => {
                return Ok(empty(widget, vec![error]));
            }
            Err(_) => return Err(ViewError::Invalid),
        };
        if values.excluded > 0 {
            issues.push(format!("{} items have no applicable numeric formula result and are excluded from this calculation.",values.excluded));
        }
        let (ids, values): (Vec<Uuid>, Vec<String>) = values.values.into_iter().unzip();
        let ids = query.parameter(ids);
        let values = query.parameter(values);
        joins.push(format!("JOIN unnest({ids}::uuid[],{values}::text[]::numeric[]) AS formula_metric(item_id,value) ON formula_metric.item_id=i.id"));
        measure = "formula_metric.value".into();
    }
    let params = query.parameters();
    let matched = db
        .query_one(
            &format!("SELECT count(*) FROM board_items i WHERE {predicate}"),
            &params[..predicate_params],
        )
        .map_err(ViewError::Database)?
        .get::<_, i64>(0) as usize;
    let raw = format!(
        "SELECT DISTINCT i.id AS item_id,{key} AS bucket,{series} AS series,{measure} AS measure FROM board_items i {} WHERE {predicate}",
        joins.join(" ")
    );
    let blanks = format!(
        "{}{}",
        if widget.include_empty {
            "TRUE"
        } else {
            "bucket<>'' AND series<>''"
        },
        if widget.aggregation == ChartAggregationKind::Count {
            ""
        } else {
            " AND measure IS NOT NULL"
        }
    );
    let calculation = match widget.aggregation {
        ChartAggregationKind::Count => "count(*)",
        ChartAggregationKind::Sum => "sum(measure)",
        ChartAggregationKind::Average => "avg(measure)",
        ChartAggregationKind::Min => "min(measure)",
        ChartAggregationKind::Max => "max(measure)",
        ChartAggregationKind::Median => {
            "percentile_cont(0.5) WITHIN GROUP(ORDER BY measure::double precision)"
        }
    };
    let rows=db.query(&format!("SELECT bucket,series,({calculation})::double precision FROM ({raw}) chart_values WHERE {blanks} GROUP BY bucket,series ORDER BY bucket,series"),&params).map_err(ViewError::Database)?;
    let plotted = db
        .query_one(
            &format!("SELECT count(DISTINCT item_id) FROM ({raw}) chart_values WHERE {blanks}"),
            &params,
        )
        .map_err(ViewError::Database)?
        .get::<_, i64>(0) as usize;
    let mut results: Vec<ChartSeries> = Vec::new();
    let axis_id = widget
        .date_column_id
        .as_deref()
        .or(widget.breakdown_column_id.as_deref());
    for row in rows {
        let key: String = row.get(0);
        let series: String = row.get(1);
        let value: f64 = row.get(2);
        if results.last().is_none_or(|result| result.id != series) {
            // SQL orders bucket first; find an existing series before adding another.
            if !results.iter().any(|result| result.id == series) {
                results.push(ChartSeries {
                    id: series.clone(),
                    name: widget.stack_column_id.as_deref().map_or_else(
                        || widget.name.clone(),
                        |id| display(schema, Some(id), &series),
                    ),
                    color: color(schema, widget.stack_column_id.as_deref(), &series),
                    points: Vec::new(),
                });
            }
        }
        results
            .iter_mut()
            .find(|result| result.id == series)
            .expect("series created")
            .points
            .push(ChartPoint {
                key: key.clone(),
                label: display(schema, axis_id, &key),
                value,
                color: color(schema, axis_id, &key),
            });
    }
    if widget.date_column_id.is_none() {
        if let Some(column) = widget
            .breakdown_column_id
            .as_ref()
            .and_then(|id| schema.columns.get(id))
        {
            if !column.labels.is_empty() {
                for series in &mut results {
                    series.points.sort_by(|a, b| {
                        let position = |point: &ChartPoint| {
                            column
                                .labels
                                .iter()
                                .find(|label| label.id == point.key)
                                .map_or(i64::MAX, |label| label.position)
                        };
                        position(a)
                            .cmp(&position(b))
                            .then_with(|| a.label.cmp(&b.label))
                    });
                }
            }
        }
    }
    let total = if matches!(
        widget.aggregation,
        ChartAggregationKind::Count | ChartAggregationKind::Sum
    ) {
        results
            .iter()
            .flat_map(|series| &series.points)
            .map(|point| point.value)
            .sum()
    } else {
        db.query_one(&format!("SELECT COALESCE(({calculation})::double precision,0) FROM ({raw}) chart_values WHERE {blanks}"),&params).map_err(ViewError::Database)?.get(0)
    };
    append_note(widget, &mut issues);
    Ok(ChartWidgetResult {
        id: widget.id.clone(),
        name: widget.name.clone(),
        kind: widget.kind,
        total,
        matched_items: matched,
        plotted_items: plotted,
        series: results,
        issues,
        map_points: None,
    })
}

fn append_note(widget: &ChartWidgetDefinition, issues: &mut Vec<String>) {
    if let Some(note) = widget
        .configuration_note
        .as_ref()
        .filter(|note| !note.trim().is_empty())
    {
        issues.push(note.clone());
    }
}

fn display(schema: &Schema, column: Option<&str>, key: &str) -> String {
    if key.is_empty() {
        return if column
            .and_then(|id| schema.columns.get(id))
            .is_some_and(|column| matches!(column.kind.as_str(), "date" | "timeline"))
        {
            "No Date"
        } else {
            "Empty"
        }
        .into();
    }
    let Some(id) = column else {
        return "Items".into();
    };
    if id == "$group" {
        return schema
            .groups
            .get(key)
            .map_or_else(|| key.into(), |(name, _)| name.clone());
    }
    if schema
        .columns
        .get(id)
        .is_some_and(|column| column.kind == "people")
    {
        return schema
            .people
            .iter()
            .find(|person| person.id == key)
            .map_or_else(|| key.into(), |person| person.name.clone());
    }
    schema
        .columns
        .get(id)
        .and_then(|column| column.labels.iter().find(|label| label.id == key))
        .map_or_else(|| key.into(), |label| label.name.clone())
}

fn color(schema: &Schema, column: Option<&str>, key: &str) -> String {
    if let Some(label) = column
        .and_then(|id| schema.columns.get(id))
        .and_then(|column| column.labels.iter().find(|label| label.id == key))
    {
        return label.color.clone();
    }
    let palette = [
        "#579bfc", "#00c875", "#a25ddc", "#fdab3d", "#ff5ac4", "#007eb5", "#9cd326", "#df2f4a",
    ];
    palette[schema
        .people
        .iter()
        .position(|person| person.id == key)
        .unwrap_or(0)
        % palette.len()]
    .into()
}
