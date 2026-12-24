#let data = json("/data.json")

#let navy = rgb("#1b365d")
#let slate = rgb("#334155")
#let muted = rgb("#64748b")
#let border = rgb("#cbd5e1")
#let surface = rgb("#f8fafc")
#let pill-bg = rgb("#e2e8f0")
#let amend-bg = rgb("#fef3c7")
#let amend-fg = rgb("#92400e")

#set document(
  title: data.document_title,
  author: data.finalization.finalized_by,
  date: auto,
)

#set page(
  paper: "us-letter",
  margin: (top: 0.85in, bottom: 0.85in, left: 0.7in, right: 0.7in),
  header: context {
    if counter(page).get().first() > 1 {
      set text(size: 8pt, fill: muted)
      grid(
        columns: (1fr, auto),
        align: (left, right),
        [#text(weight: "semibold", fill: slate, data.form.name) · #text(data.trainee.display_name)],
        [#text(font: "DejaVu Sans Mono", size: 7.5pt)[Record \##data.record.id v#data.record.version_number]],
      )
      v(-4pt)
      line(length: 100%, stroke: 0.5pt + border)
    }
  },
  footer: context {
    set text(size: 7.5pt, fill: muted)
    line(length: 100%, stroke: 0.5pt + border)
    v(3pt)
    grid(
      columns: (1fr, auto),
      align: (left, right),
      [
        Consolebook finalized record ·
        #text(font: "DejaVu Sans Mono", size: 7pt)[Record \##data.record.id v#data.record.version_number]
        ·
        #text(font: "DejaVu Sans Mono", size: 7pt)[sha256:#data.fingerprints.content_hash_short]
      ],
      [Page #counter(page).display("1 of 1", both: true)],
    )
  },
)

#set text(
  font: "Libertinus Serif",
  size: 10pt,
  fill: rgb("#0f172a"),
)
#set par(leading: 0.62em, justify: false)

#let section-heading(title) = {
  v(10pt)
  block(
    sticky: true,
    breakable: false,
    width: 100%,
    below: 6pt,
    {
      text(size: 11pt, weight: "bold", fill: navy, title)
      v(-4pt)
      line(length: 100%, stroke: 0.8pt + navy)
    },
  )
}

#let kv-cell(label, value, mono: false) = {
  stack(
    spacing: 2pt,
    text(size: 7.5pt, weight: "semibold", fill: muted, upper(label)),
    if mono {
      text(font: "DejaVu Sans Mono", size: 8.5pt, value)
    } else {
      text(size: 9.5pt, value)
    },
  )
}

// ---------------------------------------------------------------- Header band
#block(
  width: 100%,
  fill: navy,
  radius: 4pt,
  inset: (x: 14pt, y: 12pt),
  {
    grid(
      columns: (1fr, auto),
      align: (left + top, right + top),
      gutter: 10pt,
      {
        text(size: 15pt, weight: "bold", fill: white, data.form.name)
        v(2pt)
        text(
          size: 9pt,
          fill: rgb("#dbeafe"),
          [#text(data.program.name) — v#data.program.version_number (#text(data.program.label))],
        )
      },
      stack(
        dir: ttb,
        spacing: 4pt,
        align(right)[
          #box(
            fill: rgb("#ffffff22"),
            radius: 3pt,
            inset: (x: 7pt, y: 3pt),
            text(size: 8pt, weight: "semibold", fill: white, data.form.record_type_label),
          )
        ],
        align(right)[
          #text(font: "DejaVu Sans Mono", size: 8.5pt, fill: white)[
            Record \##data.record.id · v#data.record.version_number
          ]
        ],
        if data.record.version_number > 1 {
          align(right)[
            #box(
              fill: amend-bg,
              radius: 3pt,
              inset: (x: 6pt, y: 2pt),
              text(size: 7.5pt, weight: "bold", fill: amend-fg)[Amended successor version],
            )
          ]
        },
      ),
    )
  },
)

#if data.form.instructions != "" {
  v(4pt)
  block(
    width: 100%,
    inset: (x: 8pt, y: 5pt),
    stroke: (left: 2pt + border),
    text(size: 8.5pt, style: "italic", fill: slate, data.form.instructions),
  )
}

// --------------------------------------------------------- Trainee & Metadata
#v(6pt)
#block(
  width: 100%,
  fill: surface,
  stroke: 0.6pt + border,
  radius: 4pt,
  inset: 10pt,
  grid(
    columns: (1fr, 1fr, 1fr),
    row-gutter: 8pt,
    column-gutter: 12pt,
    kv-cell("Trainee", data.trainee.display_name),
    kv-cell("Employee ID", if data.trainee.employee_id != "" { data.trainee.employee_id } else { "—" }, mono: true),
    kv-cell("Title", if data.trainee.title != "" { data.trainee.title } else { "—" }),
    kv-cell("Finalized (UTC)", data.finalization.finalized_at_utc, mono: true),
    kv-cell("Finalized By", data.finalization.finalized_by),
    kv-cell("Record Schema", "Schema " + str(data.record.record_schema)),
  ),
)

// ------------------------------------------------------------ Covered Sessions
#if data.sessions.len() > 0 {
  section-heading("Covered Training Sessions")
  table(
    columns: (auto, auto, auto, 1fr, auto),
    inset: 6pt,
    stroke: 0.5pt + border,
    fill: (_, y) => if y == 0 { surface } else { none },
    align: left + top,
    table.header(
      text(size: 8.5pt, weight: "bold", fill: slate)[Operational Date],
      text(size: 8.5pt, weight: "bold", fill: slate)[Local Shift],
      text(size: 8.5pt, weight: "bold", fill: slate)[Phase],
      text(size: 8.5pt, weight: "bold", fill: slate)[Trainers],
      text(size: 8.5pt, weight: "bold", fill: slate)[Disposition],
    ),
    ..data.sessions.map(s => (
      text(font: "DejaVu Sans Mono", size: 8.5pt, s.business_date),
      stack(
        spacing: 1pt,
        text(font: "DejaVu Sans Mono", size: 8pt, s.local_window),
        text(size: 7.5pt, fill: muted, s.timezone),
      ),
      text(size: 8.5pt, s.phase_label),
      text(size: 8.5pt, s.trainers),
      text(size: 8.5pt, s.disposition),
    )).flatten()
  )
}

// ---------------------------------------------------------- Competency Ratings
#if data.rating_groups.len() > 0 {
  section-heading("Competency Ratings")
  for group in data.rating_groups {
    block(
      sticky: true,
      above: 6pt,
      below: 3pt,
      text(size: 9.5pt, weight: "bold", fill: slate, group.category),
    )
    table(
      columns: (1.5fr, 1.1fr, 1fr),
      inset: 6pt,
      stroke: 0.5pt + border,
      fill: (_, y) => if y == 0 { surface } else { none },
      align: left + top,
      table.header(
        text(size: 8.5pt, weight: "bold", fill: slate)[Competency],
        text(size: 8.5pt, weight: "bold", fill: slate)[Rating],
        text(size: 8.5pt, weight: "bold", fill: slate)[Modifiers],
      ),
      ..group.ratings.map(r => (
        stack(
          spacing: 2pt,
          text(size: 9pt, weight: "semibold", r.competency_name),
          if r.competency_description != "" {
            text(size: 8pt, fill: muted, r.competency_description)
          },
          if r.tasks_summary != "" {
            text(size: 7.5pt, fill: slate)[Tasks: #text(r.tasks_summary)]
          },
        ),
        stack(
          spacing: 2pt,
          text(size: 9pt, weight: "semibold", r.rating_display),
          text(size: 7.5pt, fill: muted, r.scale_summary),
        ),
        if r.modifiers.len() == 0 {
          text(size: 8.5pt, fill: muted)[—]
        } else {
          stack(
            spacing: 2pt,
            ..r.modifiers.map(m => text(size: 8pt)[
              #box(
                fill: pill-bg,
                radius: 2pt,
                inset: (x: 4pt, y: 1pt),
                text(font: "DejaVu Sans Mono", size: 7.5pt, weight: "bold", m.code),
              )
              #h(3pt)
              #text(m.label)
            ])
          )
        },
      )).flatten()
    )
  }
}

// ------------------------------------------------------------------ Narratives
#if data.narratives.len() > 0 {
  section-heading("Narratives")
  for item in data.narratives {
    block(
      width: 100%,
      above: 6pt,
      below: 6pt,
      stroke: 0.5pt + border,
      radius: 3pt,
      inset: 8pt,
      {
        grid(
          columns: (1fr, auto),
          align: (left, right),
          text(size: 9.5pt, weight: "bold", fill: navy, item.prompt),
          text(size: 7.5pt, fill: muted, if item.required { "Required" } else { "Optional" }),
        )
        v(4pt)
        if item.text == "" {
          text(size: 9pt, style: "italic", fill: muted)[No narrative text recorded.]
        } else {
          text(size: 9.5pt, item.text)
        }
      },
    )
  }
}

// ------------------------------------------------------ Linked Daily Reports
#if data.daily_reports.len() > 0 {
  section-heading("Pinned Daily Observation Reports")
  table(
    columns: (auto, auto, 1fr),
    inset: 6pt,
    stroke: 0.5pt + border,
    fill: (_, y) => if y == 0 { surface } else { none },
    align: left + top,
    table.header(
      text(size: 8.5pt, weight: "bold", fill: slate)[Record],
      text(size: 8.5pt, weight: "bold", fill: slate)[Version],
      text(size: 8.5pt, weight: "bold", fill: slate)[Pinned Content Hash (SHA-256)],
    ),
    ..data.daily_reports.map(d => (
      text(font: "DejaVu Sans Mono", size: 8.5pt)[\##d.record_id],
      text(font: "DejaVu Sans Mono", size: 8.5pt)[v#d.version_number],
      text(font: "DejaVu Sans Mono", size: 7.5pt, d.content_hash),
    )).flatten()
  )
}

// ------------------------------------------------------- Review & Attribution
#if data.review.len() > 0 or data.attribution.len() > 0 {
  section-heading("Review & Attribution")
  if data.review.len() > 0 {
    table(
      columns: (auto, auto, auto, 1fr),
      inset: 5pt,
      stroke: 0.5pt + border,
      fill: (_, y) => if y == 0 { surface } else { none },
      table.header(
        text(size: 8.5pt, weight: "bold", fill: slate)[Decision],
        text(size: 8.5pt, weight: "bold", fill: slate)[Reviewer],
        text(size: 8.5pt, weight: "bold", fill: slate)[Decided (UTC)],
        text(size: 8.5pt, weight: "bold", fill: slate)[Comment],
      ),
      ..data.review.map(rv => (
        text(size: 8.5pt, weight: "semibold", rv.decision),
        text(size: 8.5pt, rv.reviewer),
        text(font: "DejaVu Sans Mono", size: 7.5pt, rv.decided_at_utc),
        text(size: 8.5pt, if rv.comment != "" { rv.comment } else { "—" }),
      )).flatten()
    )
    v(6pt)
  }
  if data.attribution.len() > 0 {
    text(size: 8.5pt, weight: "semibold", fill: slate)[Contributor trail:]
    v(2pt)
    for ev in data.attribution {
      block(
        above: 2pt,
        below: 2pt,
        text(size: 8pt, fill: slate)[
          #text(font: "DejaVu Sans Mono", size: 7.5pt, fill: muted, ev.recorded_at_utc)
          #h(6pt)
          #text(weight: "semibold", ev.kind)
          —
          #text(ev.actor)
          #if ev.to != "" { [ → #text(ev.to)] }
        ],
      )
    }
  }
}

// --------------------------------------------------- Integrity & Provenance
#block(
  breakable: false,
  width: 100%,
  {
    section-heading("Integrity & Provenance")
    block(
      width: 100%,
      fill: surface,
      stroke: 0.6pt + border,
      radius: 4pt,
      inset: 9pt,
      {
        grid(
          columns: (auto, 1fr),
          column-gutter: 10pt,
          row-gutter: 4pt,
          text(size: 8pt, weight: "semibold", fill: muted)[Content hash],
          text(font: "DejaVu Sans Mono", size: 7.5pt, data.fingerprints.content_hash),
          text(size: 8pt, weight: "semibold", fill: muted)[Chain hash],
          text(font: "DejaVu Sans Mono", size: 7.5pt, data.fingerprints.chain_hash),
          ..if data.record.predecessor_content_hash != "" {
            (
              text(size: 8pt, weight: "semibold", fill: muted)[Predecessor hash],
              text(font: "DejaVu Sans Mono", size: 7.5pt, data.record.predecessor_content_hash),
            )
          } else { () },
          text(size: 8pt, weight: "semibold", fill: muted)[Installation ID],
          text(font: "DejaVu Sans Mono", size: 7.5pt, data.instance),
          text(size: 8pt, weight: "semibold", fill: muted)[Policy checks],
          text(size: 8pt, data.finalization.policy_summary),
        )
        v(5pt)
        text(size: 7.5pt, fill: muted)[
          This PDF is a deterministic presentation rendered from the immutable finalized
          record envelope (#text(font: "DejaVu Sans Mono", size: 7pt, data.canonicalization)).
          The structured export archive remains authoritative and verifies offline with
          #text(font: "DejaVu Sans Mono", size: 7pt)[consolebook-server export verify].
        ]
      },
    )
  },
)
