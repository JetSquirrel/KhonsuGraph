//! One plot's panel: its chart, card, text, table or graph, and the SQL on its
//! back.

use super::*;

impl Dashboard {
    /// The canvas for graph panel `ix`, made on first use and fed the
    /// panel's data whenever a run brings new data.
    pub(super) fn graph_canvas(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<GraphCanvas>> {
        let plot = &self.plots[ix];
        let data = plot.graph.clone()?;
        let name = plot.name.clone();
        let caption = plot.caption.clone();
        let group = plot.group.clone();
        let (labels, highlight) = (plot.labels.clone(), plot.highlight.clone());
        let style = plot.style.clone();
        let enlarged = self.maximized.as_deref() == Some(name.as_str());
        if !self.graph_canvases.contains_key(&name) {
            let canvas = cx.new(|cx| GraphCanvas::new(window, cx));
            let picked = name.clone();
            let subscription = cx.subscribe(&canvas, move |this, _, event: &CanvasEvent, cx| match event {
                CanvasEvent::NodeSelected(node) => this.pick_node(&picked, node, cx),
            });
            self.graph_canvases.insert(name.clone(), (canvas, None, subscription));
        }
        let (canvas, shown, _) = self.graph_canvases.get_mut(&name)?;
        let canvas = canvas.clone();
        if shown.as_ref().is_none_or(|old| !Arc::ptr_eq(old, &data)) {
            *shown = Some(data.clone());
            canvas.update(cx, |canvas, cx| {
                canvas.configure(caption, group, true, cx);
                canvas.set_style(style);
                canvas.set_look(labels.as_deref(), highlight.as_deref(), cx);
                canvas.set_compact(!enlarged, window, cx);
                canvas.set_data((*data).clone(), window, cx);
            });
        }
        Some(canvas)
    }

    /// One panel of the grid: the plot, or — turned over by the SQL button
    /// in its top-right corner — the SQL behind it. Beside that button, the
    /// comment button opens the plot's comment card over the dashboard.
    /// Both stay out of the way until the pointer is over the plot, except
    /// that a plot with open threads keeps their count in sight.
    pub(super) fn render_plot(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = SharedString::from(format!("dashboard-plot-{ix}"));
        let shown = self.sql_shown.contains(&self.plots[ix].name);
        let face = if shown {
            self.render_sql(ix, cx)
        } else {
            self.render_plot_face(ix, window, cx)
        };
        let name = self.plots[ix].name.clone();
        // Icons, like the comment and enlarge buttons beside it: the query
        // behind the plot as code, and the plot to turn back to.
        let toggle = Button::new(("dashboard-sql", ix))
            .xsmall()
            .ghost()
            .icon(Icon::new(if shown {
                AssetIcon::ChartNoAxesColumn
            } else {
                AssetIcon::Code
            }))
            .tooltip(if shown {
                tr("dashboard.sql.hide_tooltip")
            } else {
                tr("dashboard.sql.show_tooltip")
            })
            .on_click(cx.listener({
                let name = name.clone();
                move |this, _, _, cx| {
                    if !this.sql_shown.remove(&name) {
                        this.sql_shown.insert(name.clone());
                    }
                    cx.notify();
                }
            }));
        let is_max = self.maximized.as_deref() == Some(name.as_str());
        let maximize = Button::new(("dashboard-maximize", ix))
            .xsmall()
            .ghost()
            .icon(Icon::new(if is_max {
                AssetIcon::Minimize2
            } else {
                AssetIcon::Maximize2
            }))
            .tooltip(if is_max {
                tr("dashboard.restore_plot.tooltip")
            } else {
                tr("dashboard.maximize.tooltip")
            })
            .on_click(cx.listener({
                let name = name.clone();
                move |this, _, window, cx| {
                    this.toggle_maximized(&name, window, cx);
                }
            }));
        // A text panel runs no query: there is no SQL to show.
        let has_sql = self.plots[ix].kind != "text";
        let comments = self.render_comment_button(ix, window, cx);
        let open = self.comments.open_on(&name);
        let commenting = self.comment_open.as_deref() == Some(name.as_str());
        let hover_only = |this: Div, keep: bool| {
            if keep {
                this
            } else {
                this.opacity(0.)
                    .group_hover(group.clone(), |style| style.opacity(1.))
            }
        };
        div()
            .size_full()
            .relative()
            .group(group.clone())
            .child(face)
            .child(
                h_flex()
                    .absolute()
                    .top_1p5()
                    .right_2()
                    .gap_0p5()
                    .child(hover_only(div(), open > 0 || commenting).child(comments))
                    .when(has_sql, |this| {
                        this.child(
                            hover_only(div(), shown)
                                .rounded(cx.theme().radius)
                                .bg(cx.theme().background)
                                .child(toggle),
                        )
                    })
                    .child(
                        div()
                            .rounded(cx.theme().radius)
                            .bg(cx.theme().background)
                            .child(maximize),
                    ),
            )
            .into_any_element()
    }

    /// The query a plot last ran — with the current picks applied so it runs as
    /// it stands in a query tab — or, before it has run, the query as written.
    pub(super) fn render_sql(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let plot = &self.plots[ix];
        let title = plot.title.clone();
        let language = self
            .spec
            .as_ref()
            .and_then(|spec| spec.queries.iter().find(|q| q.name == plot.query))
            .map(|q| q.language)
            .unwrap_or(khonsu_core::Language::Cypher);
        let sql = self
            .outcomes
            .get(&plot.query)
            .map(|(sql, _)| sql.clone())
            .or_else(|| {
                self.spec.as_ref().and_then(|spec| {
                    spec.queries
                        .iter()
                        .find(|q| q.name == plot.query)
                        .map(|q| q.text.clone())
                })
            })
            .unwrap_or_default();
        let sql = sql.trim().to_string();
        let styles = if language == khonsu_core::Language::Sql {
            crate::spec::highlight::sql_styles(&sql, &*cx.theme().highlight_theme)
        } else {
            Vec::new()
        };
        let copied = sql.clone();
        let opened = sql.clone();
        // Headed as the plot's face is, so flipping to the query does not move
        // the title.
        v_flex()
            .size_full()
            .px(px(CARD_INSET))
            .pt_3()
            .pb(px(CARD_INSET))
            .gap_2()
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::MEDIUM)
                    .text_ellipsis()
                    .pr_16()
                    .child(title),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(("dashboard-sql-copy", ix))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Copy)
                            .tooltip(tr("dashboard.sql.copy"))
                            .on_click(move |_, _, cx: &mut App| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))
                            }),
                    )
                    .child(
                        Button::new(("dashboard-sql-open", ix))
                            .xsmall()
                            .ghost()
                            .label(tr("dashboard.sql.open"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(DashboardEvent::OpenQuery {
                                    language,
                                    text: opened.clone(),
                                })
                            })),
                    ),
            )
            .child(
                div()
                    .id(("dashboard-sql-text", ix))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_xs()
                    .child(StyledText::new(sql).with_highlights(styles)),
            )
            .into_any_element()
    }

    pub(super) fn render_plot_face(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.plots[ix].kind == "card" && self.plots[ix].failure.is_none() {
            let size = self
                .card_sizes
                .get(&ix)
                .copied()
                .unwrap_or_else(|| self.card_value_size(ix));
            return render_card(&self.plots[ix], size, cx);
        }
        if self.plots[ix].kind == "text" {
            return render_text(&self.plots[ix], cx);
        }
        let (title, mut notice, failure, shows_table, legacy_fallback, is_empty) = {
            let plot = &self.plots[ix];
            let is_empty = match plot.kind.as_str() {
                "graph" => plot.graph.as_ref().is_none_or(|g| g.is_empty()),
                _ => self.results.get(&plot.query).is_none_or(|r| r.rows.is_empty()),
            };
            (
                plot.title.clone(),
                plot.notice.clone(),
                plot.failure.clone(),
                plot.shows_table(),
                plot.legacy_fallback,
                is_empty,
            )
        };
        let drawn = !shows_table && failure.is_none() && !is_empty;
        if failure.is_none() && self.is_pickable(&self.plots[ix].name) {
            let hint = tr("dashboard.filter.hint").to_string();
            notice = Some(match notice.take() {
                Some(notice) => crate::i18n::join(&notice, &hint),
                None => hint,
            });
        }
        let axes = drawn.then(|| {
            let plot = &self.plots[ix];
            let graph = plot.graph.as_ref();
            let nodes = graph.map_or(0, |g| g.nodes.len());
            let mut counts = trf(
                "dashboard.graph.counts",
                &[&nodes.to_string(), &graph.map_or(0, |g| g.edges.len()).to_string()],
            );
            // Say when the picture is not the whole result: rows the
            // dashboard dropped, or nodes past what the canvas draws.
            if let Some(rows) = plot.graph_rows_cut {
                counts = crate::i18n::join(&counts, &trf("dashboard.graph.rows_cut", &[&rows.to_string()]));
            }
            if nodes > crate::ui::canvas::NODE_LIMIT {
                counts = crate::i18n::join(
                    &counts,
                    &trf("canvas.truncated", &[&crate::ui::canvas::NODE_LIMIT.to_string(), &nodes.to_string()]),
                );
            }
            counts
        });
        let subtitle = match (axes, notice) {
            (Some(axes), Some(notice)) => Some(crate::i18n::join(&axes, &notice)),
            (axes, notice) => axes.or(notice),
        };
        let legacy_banner = legacy_fallback.then(|| self.plots[ix].notice.clone()).flatten();

        let body = if let Some(message) = failure {
            div()
                .size_full()
                .p_3()
                .child(
                    Alert::error(("dashboard-plot-error", ix), message)
                        .title(tr("dashboard.plot_failed")),
                )
                .into_any_element()
        } else if shows_table {
            let table = self.render_table(ix, window, cx);
            match legacy_banner {
                Some(banner) => v_flex()
                    .size_full()
                    .child(
                        div()
                            .flex_none()
                            .px(px(CARD_INSET))
                            .pb_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(banner),
                    )
                    .child(div().flex_1().min_h_0().child(table))
                    .into_any_element(),
                None => table,
            }
        } else if is_empty {
            empty_panel(cx)
        } else {
            match self.graph_canvas(ix, window, cx) {
                Some(canvas) => div().size_full().child(canvas).into_any_element(),
                None => empty_panel(cx),
            }
        };

        v_flex()
            .size_full()
            .child(
                v_flex()
                    .w_full()
                    .flex_none()
                    .px(px(CARD_INSET))
                    .pt_3()
                    .pb_1()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1p5()
                            // Clear of the SQL and comment buttons.
                            .pr_16()
                            .child(
                                div()
                                    .min_w_0()
                                    .text_base()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_ellipsis()
                                    .child(title),
                            )
                            .when_some(subtitle, |this, subtitle| {
                                this.child(plot_info(ix, subtitle, cx))
                            }),
                    ),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// A `table` plot draws its query's grid; the query is guaranteed to have
    /// succeeded, because `prepare` would have made the failure otherwise.
    pub(super) fn render_table(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self.plots[ix].query.clone();
        let Some(result) = self.results.get(&query).cloned() else {
            return empty_panel(cx);
        };
        if self.tables[ix].is_none() {
            let delegate = SpecTableDelegate::new(result.clone());
            let table = cx.new(|cx| TableState::new(delegate, window, cx));
            let plot = self.plots[ix].name.clone();
            if self.is_pickable(&plot) {
                // A row selected — by click or by the arrow keys — is a pick;
                // the table's own highlight is what shows it. The row is a
                // position in the shown order, which a sort may have changed.
                let picked_from = result.clone();
                let subscription =
                    cx.subscribe(&table, move |this, table, event: &TableEvent, cx| {
                        if let TableEvent::SelectRow(row) = event {
                            let row = table.read(cx).delegate().source_row(*row);
                            this.pick_row(&plot, &picked_from, row, false, cx);
                        }
                    });
                self.table_subscriptions
                    .push((table.entity_id(), subscription));
            }
            // After a sort, the selected row moves to where its row went.
            let subscription = cx.observe(&table, |_, table, cx| {
                table.update(cx, |table, cx| {
                    let Some(before) = table.delegate_mut().resorted.take() else {
                        return;
                    };
                    let Some(selected) = table.selected_row() else {
                        return;
                    };
                    let row = before.get(selected).copied().unwrap_or(selected);
                    if let Some(shown) = table.delegate().order.iter().position(|&r| r == row) {
                        table.set_selected_row(shown, cx);
                    }
                });
            });
            self.table_subscriptions
                .push((table.entity_id(), subscription));
            self.tables[ix] = Some(table);
        }
        let table = self.tables[ix].clone().expect("built just above");
        let truncated = result.truncated;
        let row_count = result.rows.len();
        let rows = table
            .read(cx)
            .vertical_scroll_handle
            .0
            .borrow()
            .base_handle
            .clone();
        // Stripes only once the rows fill the panel: striping pads a short
        // table with empty rows down to the panel's foot, which reads as
        // rows of nothing rather than as the end of the data.
        let overflows = rows.max_offset().y > px(0.);
        let wheel = self.wheel.clone();
        v_flex()
            .size_full()
            .when(truncated, |this| {
                this.child(
                    Alert::warning(
                        ("dashboard-truncated", ix),
                        trf("results.truncated", &[&row_count.to_string()]),
                    )
                    .banner()
                    .small(),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(
                        DataTable::new(&table)
                            .small()
                            .stripe(overflows)
                            .scrollbar_visible(true, true),
                    )
                    // Where the table sits, and a hitbox over it, for the
                    // wheel to tell whether it is on screen and under the
                    // pointer (see `wheel`).
                    .child(
                        canvas(
                            move |b, window, _| {
                                let hitbox = window.insert_hitbox(b, HitboxBehavior::Normal);
                                wheel.table_laid_out(ix, hitbox.id, b, rows.clone());
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    ),
            )
            .into_any_element()
    }
}

pub(super) fn render_card(plot: &PreparedPlot, size: f32, cx: &App) -> AnyElement {
    let value = plot.card.clone().unwrap_or_default();
    let tone = plot
        .tone
        .as_deref()
        .and_then(|name| crate::ui::palette::tone(name, cx));
    v_flex()
        .size_full()
        .px(px(CARD_INSET))
        .py_3()
        .gap_1()
        .justify_center()
        .overflow_hidden()
        // A toned card says so across its top, the way a status strip does;
        // the label underneath says what the colour means. The strip bends
        // with the card's corners — just inside its 1px border — since the
        // card clips its content to a rectangle, not to its rounded shape.
        .when_some(tone, |this, (rule, _)| {
            this.border_t_3()
                .border_color(rule)
                .rounded_t(px(PANEL_RADIUS - 1.))
        })
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .text_ellipsis()
                .child(plot.title.clone()),
        )
        .child(
            // A number is never ellipsized while a smaller size fits it:
            // `11,439,7…` reads as a different number.
            div()
                .text_size(px(size))
                .line_height(px(size * 1.25))
                // Regular weight: the size already makes it the headline, and
                // a row of bold numbers shouts over the charts below it.
                .font_weight(FontWeight::NORMAL)
                .whitespace_nowrap()
                .text_ellipsis()
                .when_some(tone, |this, (_, ink)| this.text_color(ink))
                .child(value),
        )
        .when_some(plot.note.clone(), |this, note| {
            this.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .text_ellipsis()
                    .child(note),
            )
        })
        .when_some(plot.notice.clone(), |this, notice| {
            this.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .text_ellipsis()
                    .child(notice),
            )
        })
        .into_any_element()
}

/// A `text` panel: a heading and the words under it, left-aligned like the
/// cards' labels so a dashboard's sections read down one edge.
pub(super) fn render_text(plot: &PreparedPlot, cx: &App) -> AnyElement {
    v_flex()
        .size_full()
        // Inset to the cards' content, so the heading and the card labels
        // under it start on one edge.
        .px(px(CARD_INSET + 1.))
        .py_3()
        .gap_1()
        .justify_center()
        .overflow_hidden()
        .when(!plot.title.is_empty(), |this| {
            this.child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::MEDIUM)
                    .text_ellipsis()
                    .child(plot.title.clone()),
            )
        })
        .when_some(plot.text.clone(), |this, text| {
            this.child(
                div()
                    .text_base()
                    .text_color(cx.theme().muted_foreground)
                    .child(text),
            )
        })
        .into_any_element()
}

/// The info mark beside a plot's title, as in a Grafana panel: what is plotted
/// and what a click does, shown when the pointer rests on it. A button, so its
/// tooltip shows and looks like the SQL and comment buttons' beside it.
pub(super) fn plot_info(ix: usize, text: String, cx: &App) -> impl IntoElement {
    Button::new(("dashboard-plot-info", ix))
        .xsmall()
        .ghost()
        .icon(Icon::new(IconName::Info).text_color(cx.theme().muted_foreground))
        .tooltip(text)
}

/// The plot body when no rows or graph elements were returned.
pub(super) fn empty_panel(cx: &App) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .p_4()
        .gap_2()
        .child(
            Icon::new(AssetIcon::ChartNoAxesColumn)
                .large()
                .text_color(cx.theme().muted_foreground.alpha(0.5)),
        )
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_center()
                .child(tr("dashboard.empty_rows")),
        )
        .into_any_element()
}
