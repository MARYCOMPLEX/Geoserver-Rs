//! 100% offline `minijinja` HTML browsable views for all 6 OGC APIs (`OAC-04`).
//!
//! ZERO external CDN URLs, scripts, fonts, or stylesheets: every template uses
//! strictly inline CSS and inline SVG geometry previews so air-gapped deployments
//! render cleanly with zero outbound HTTP requests.

use gs_kernel::{GsError, GsResult};
use minijinja::{context, Environment};
use serde::Serialize;
use serde_json::Value;

/// Compiled offline HTML template renderer backed by [`minijinja`].
pub struct HtmlRenderer {
    env: Environment<'static>,
}

impl std::fmt::Debug for HtmlRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HtmlRenderer")
            .field("offline", &true)
            .finish()
    }
}

impl Default for HtmlRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl HtmlRenderer {
    /// Compile all embedded offline HTML templates into a reusable [`Environment`].
    #[must_use]
    pub fn new() -> Self {
        let mut env = Environment::new();
        env.set_auto_escape_callback(|_| minijinja::AutoEscape::Html);

        env.add_template("base.html", BASE_TEMPLATE)
            .expect("valid base template");
        env.add_template("landing.html", LANDING_TEMPLATE)
            .expect("valid landing template");
        env.add_template("conformance.html", CONFORMANCE_TEMPLATE)
            .expect("valid conformance template");
        env.add_template("openapi.html", OPENAPI_TEMPLATE)
            .expect("valid openapi template");
        env.add_template("collections.html", COLLECTIONS_TEMPLATE)
            .expect("valid collections template");
        env.add_template("collection.html", COLLECTION_TEMPLATE)
            .expect("valid collection template");
        env.add_template("items.html", ITEMS_TEMPLATE)
            .expect("valid items template");
        env.add_template("item.html", ITEM_TEMPLATE)
            .expect("valid item template");
        env.add_template("tilesets.html", TILESETS_TEMPLATE)
            .expect("valid tilesets template");
        env.add_template("tms_list.html", TMS_LIST_TEMPLATE)
            .expect("valid tms_list template");
        env.add_template("tms_detail.html", TMS_DETAIL_TEMPLATE)
            .expect("valid tms_detail template");
        env.add_template("styles.html", STYLES_TEMPLATE)
            .expect("valid styles template");
        env.add_template("style_detail.html", STYLE_DETAIL_TEMPLATE)
            .expect("valid style_detail template");
        env.add_template("processes.html", PROCESSES_TEMPLATE)
            .expect("valid processes template");
        env.add_template("process_detail.html", PROCESS_DETAIL_TEMPLATE)
            .expect("valid process_detail template");
        env.add_template("jobs.html", JOBS_TEMPLATE)
            .expect("valid jobs template");
        env.add_template("job_detail.html", JOB_DETAIL_TEMPLATE)
            .expect("valid job_detail template");
        env.add_template("json_doc.html", JSON_DOC_TEMPLATE)
            .expect("valid json_doc template");

        Self { env }
    }

    /// Render a named embedded template with serializable context.
    pub fn render<S: Serialize>(&self, template_name: &str, ctx: S) -> GsResult<String> {
        let tmpl = self.env.get_template(template_name).map_err(|e| {
            GsError::internal(format!("missing HTML template '{template_name}': {e}"))
        })?;
        tmpl.render(ctx).map_err(|e| {
            GsError::internal(format!("HTML template '{template_name}' render error: {e}"))
        })
    }

    /// Render any JSON payload inside a clean offline preformatted view.
    pub fn render_json_view(
        &self,
        page_title: &str,
        api_name: &str,
        root_href: &str,
        payload: &Value,
        links: &[crate::OgcLink],
    ) -> GsResult<String> {
        let pretty = serde_json::to_string_pretty(payload).unwrap_or_else(|_| "{}".to_owned());
        self.render(
            "json_doc.html",
            context! {
                page_title => page_title,
                api_name => api_name,
                root_href => root_href,
                pretty_json => pretty,
                links => links,
            },
        )
    }
}

const BASE_TEMPLATE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{{ page_title }} — GeoServer-RS</title>
<style>
:root { --bg:#f8fafc; --fg:#0f172a; --muted:#475569; --card:#ffffff; --border:#e2e8f0; --accent:#0369a1; --accent-soft:#e0f2fe; --code-bg:#f1f5f9; }
* { box-sizing: border-box; }
body { margin:0; font-family: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; background:var(--bg); color:var(--fg); line-height:1.5; }
header { background:#0f172a; color:#f8fafc; padding:0.9rem 1.5rem; display:flex; align-items:center; justify-content:space-between; flex-wrap:wrap; gap:0.5rem; }
header a { color:#38bdf8; text-decoration:none; font-weight:600; }
header .brand { font-size:1.05rem; letter-spacing:0.01em; }
main { max-width:1120px; margin:1.5rem auto; padding:0 1.25rem 2.5rem; }
h1 { margin:0 0 0.5rem; font-size:1.55rem; }
h2 { margin:1.5rem 0 0.65rem; font-size:1.15rem; border-bottom:1px solid var(--border); padding-bottom:0.3rem; }
p.lead { color:var(--muted); margin-top:0; }
.card { background:var(--card); border:1px solid var(--border); border-radius:8px; padding:1rem 1.2rem; margin-bottom:1rem; }
.badge { display:inline-block; background:var(--accent-soft); color:var(--accent); font-size:0.78rem; font-weight:600; padding:0.15rem 0.5rem; border-radius:999px; margin-right:0.35rem; }
table { width:100%; border-collapse:collapse; font-size:0.9rem; background:var(--card); }
th, td { text-align:left; border-bottom:1px solid var(--border); padding:0.55rem 0.7rem; vertical-align:top; }
th { background:#f1f5f9; font-weight:600; }
code, pre { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size:0.86rem; }
code { background:var(--code-bg); padding:0.1rem 0.35rem; border-radius:4px; }
pre { background:var(--code-bg); padding:0.9rem; border-radius:6px; overflow-x:auto; border:1px solid var(--border); }
a { color:var(--accent); }
ul.links { list-style:none; padding:0; margin:0; display:flex; flex-wrap:wrap; gap:0.5rem; }
ul.links li a { display:inline-block; padding:0.3rem 0.65rem; border:1px solid var(--border); border-radius:6px; background:var(--card); text-decoration:none; font-size:0.86rem; }
ul.links li a:hover { border-color:var(--accent); background:var(--accent-soft); }
.grid { display:grid; grid-template-columns: repeat(auto-fill, minmax(290px, 1fr)); gap:1rem; }
.svg-preview { border:1px solid var(--border); border-radius:6px; background:#f8fafc; max-width:100%; display:block; }
footer { text-align:center; color:var(--muted); font-size:0.82rem; padding:1.25rem; border-top:1px solid var(--border); }
</style>
</head>
<body>
<header>
  <div class="brand">GeoServer-RS &middot; {{ api_name }}</div>
  <nav><a href="{{ root_href }}">Landing Page</a></nav>
</header>
<main>
{% block content %}{% endblock %}
</main>
<footer>GeoServer-RS OGC API Suite &mdash; Offline Air-Gapped HTML View</footer>
</body>
</html>
"#;

const LANDING_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>{{ title }}</h1>
{% if description %}<p class="lead">{{ description }}</p>{% endif %}
<div class="card">
  <h2>Available Resources</h2>
  <ul class="links">
  {% for lnk in links %}
    <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }} <span class="badge">{{ lnk.rel }}</span></a></li>
  {% endfor %}
  </ul>
</div>
{% endblock %}
"#;

const CONFORMANCE_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>Conformance Classes</h1>
<p class="lead">This service implements the following OGC API conformance classes.</p>
<div class="card">
  <ul>
  {% for uri in conforms_to %}
    <li><code>{{ uri }}</code></li>
  {% endfor %}
  </ul>
</div>
{% endblock %}
"#;

const OPENAPI_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>{{ title }} &mdash; OpenAPI {{ openapi_version }}</h1>
<p class="lead">{{ description }}</p>
<div class="card">
  <h2>Endpoints</h2>
  <table>
    <thead><tr><th>Path</th><th>Methods</th><th>Summary</th></tr></thead>
    <tbody>
    {% for ep in endpoints %}
      <tr>
        <td><code>{{ ep.path }}</code></td>
        <td>{% for m in ep.methods %}<span class="badge">{{ m }}</span>{% endfor %}</td>
        <td>{{ ep.summary }}</td>
      </tr>
    {% endfor %}
    </tbody>
  </table>
</div>
<div class="card">
  <h2>OpenAPI 3.1 JSON Specification</h2>
  <pre>{{ pretty_json }}</pre>
</div>
{% endblock %}
"#;

const COLLECTIONS_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>Collections ({{ collections|length }})</h1>
<div class="grid">
{% for col in collections %}
  <div class="card">
    <h2 style="margin-top:0">{{ col.title or col.id }}</h2>
    <p><code>{{ col.id }}</code></p>
    {% if col.description %}<p class="lead">{{ col.description }}</p>{% endif %}
    <ul class="links">
    {% for lnk in col.links %}
      <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
    {% endfor %}
    </ul>
  </div>
{% endfor %}
</div>
{% if links %}
<div class="card">
  <h2>Links</h2>
  <ul class="links">{% for lnk in links %}<li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>{% endfor %}</ul>
</div>
{% endif %}
{% endblock %}
"#;

const COLLECTION_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>{{ collection.title or collection.id }}</h1>
<p class="lead">Collection ID: <code>{{ collection.id }}</code></p>
{% if collection.description %}<p>{{ collection.description }}</p>{% endif %}
{% if collection.extent %}
<div class="card">
  <h2>Spatial &amp; Temporal Extent</h2>
  <pre>{{ extent_json }}</pre>
</div>
{% endif %}
{% if collection.crs %}
<div class="card">
  <h2>Supported CRS</h2>
  <ul>{% for c in collection.crs %}<li><code>{{ c }}</code></li>{% endfor %}</ul>
</div>
{% endif %}
<div class="card">
  <h2>Links</h2>
  <ul class="links">
  {% for lnk in collection.links %}
    <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
  {% endfor %}
  </ul>
</div>
{% endblock %}
"#;

const ITEMS_TEMPLATE: &str = r##"{% extends "base.html" %}
{% block content %}
<h1>Features: {{ collection_title }}</h1>
<p class="lead">Returned: <strong>{{ number_returned }}</strong>{% if number_matched is not none %} / Matched: <strong>{{ number_matched }}</strong>{% endif %} &middot; CRS: <code>{{ crs_uri }}</code></p>
{% if svg_paths %}
<div class="card">
  <h2>Offline Vector Preview</h2>
  <svg class="svg-preview" viewBox="0 0 600 260" width="600" height="260">
    <rect x="0" y="0" width="600" height="260" fill="#f1f5f9"/>
    {% for p in svg_paths %}
      {% if p.kind == "circle" %}
        <circle cx="{{ p.cx }}" cy="{{ p.cy }}" r="4" fill="#0284c7" stroke="#0f172a" stroke-width="1"/>
      {% elif p.kind == "polygon" %}
        <path d="{{ p.d }}" fill="#38bdf8" fill-opacity="0.4" stroke="#0369a1" stroke-width="1.5"/>
      {% else %}
        <path d="{{ p.d }}" fill="none" stroke="#0369a1" stroke-width="2"/>
      {% endif %}
    {% endfor %}
  </svg>
</div>
{% endif %}
<div class="card">
  <h2>Feature Table</h2>
  <table>
    <thead>
      <tr>
        <th>ID</th>
        <th>Geometry</th>
        {% for col in columns %}<th>{{ col }}</th>{% endfor %}
      </tr>
    </thead>
    <tbody>
    {% for row in rows %}
      <tr>
        <td><a href="{{ row.href }}"><code>{{ row.id }}</code></a></td>
        <td><span class="badge">{{ row.geom_type }}</span></td>
        {% for val in row.values %}<td>{{ val }}</td>{% endfor %}
      </tr>
    {% endfor %}
    </tbody>
  </table>
</div>
<div class="card">
  <h2>Navigation &amp; Formats</h2>
  <ul class="links">
  {% for lnk in links %}
    <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
  {% endfor %}
  </ul>
</div>
{% endblock %}
"##;

const ITEM_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>Feature <code>{{ feature_id }}</code></h1>
<p class="lead">Collection: <code>{{ collection_id }}</code> &middot; CRS: <code>{{ crs_uri }}</code></p>
<div class="card">
  <h2>Attributes</h2>
  <table>
    <thead><tr><th>Property</th><th>Value</th></tr></thead>
    <tbody>
    {% for prop in properties %}
      <tr><td><code>{{ prop.key }}</code></td><td>{{ prop.value }}</td></tr>
    {% endfor %}
    </tbody>
  </table>
</div>
<div class="card">
  <h2>GeoJSON Representation</h2>
  <pre>{{ pretty_json }}</pre>
</div>
<div class="card">
  <ul class="links">
  {% for lnk in links %}
    <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
  {% endfor %}
  </ul>
</div>
{% endblock %}
"#;

const TILESETS_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>{{ heading }}</h1>
<div class="grid">
{% for ts in tilesets %}
  <div class="card">
    <h2 style="margin-top:0">{{ ts.title or ts.tileMatrixSetId }}</h2>
    <p><span class="badge">{{ ts.dataType }}</span> <code>{{ ts.tileMatrixSetId }}</code></p>
    <p>CRS: <code>{{ ts.crs }}</code></p>
    <ul class="links">
    {% for lnk in ts.links %}
      <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
    {% endfor %}
    </ul>
  </div>
{% endfor %}
</div>
{% endblock %}
"#;

const TMS_LIST_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>Tile Matrix Sets</h1>
<div class="grid">
{% for tms in tile_matrix_sets %}
  <div class="card">
    <h2 style="margin-top:0">{{ tms.title or tms.id }}</h2>
    <p><code>{{ tms.id }}</code></p>
    <ul class="links">
    {% for lnk in tms.links %}
      <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
    {% endfor %}
    </ul>
  </div>
{% endfor %}
</div>
{% endblock %}
"#;

const TMS_DETAIL_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>TileMatrixSet: {{ title }}</h1>
<p class="lead">ID: <code>{{ id }}</code> &middot; CRS: <code>{{ crs }}</code></p>
<div class="card">
  <h2>Tile Matrices ({{ matrices|length }} zoom levels)</h2>
  <table>
    <thead><tr><th>Zoom / ID</th><th>Scale Denominator</th><th>Cell Size</th><th>Matrix (W &times; H)</th><th>Tile (W &times; H)</th></tr></thead>
    <tbody>
    {% for m in matrices %}
      <tr>
        <td><code>{{ m.id }}</code></td>
        <td>{{ m.scaleDenominator }}</td>
        <td>{{ m.cellSize }}</td>
        <td>{{ m.matrixWidth }} &times; {{ m.matrixHeight }}</td>
        <td>{{ m.tileWidth }} &times; {{ m.tileHeight }}</td>
      </tr>
    {% endfor %}
    </tbody>
  </table>
</div>
{% endblock %}
"#;

const STYLES_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>{{ heading }}</h1>
<div class="grid">
{% for st in styles %}
  <div class="card">
    <h2 style="margin-top:0">{{ st.title or st.id }}</h2>
    <p><code>{{ st.id }}</code></p>
    <ul class="links">
    {% for lnk in st.links %}
      <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
    {% endfor %}
    </ul>
  </div>
{% endfor %}
</div>
{% endblock %}
"#;

const STYLE_DETAIL_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>Style: {{ style_id }}</h1>
<p class="lead">Format: <span class="badge">{{ format_label }}</span></p>
<div class="card">
  <h2>Stylesheet Source</h2>
  <pre>{{ raw_content }}</pre>
</div>
<div class="card">
  <h2>Links</h2>
  <ul class="links">
  {% for lnk in links %}
    <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
  {% endfor %}
  </ul>
</div>
{% endblock %}
"#;

const PROCESSES_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>Spatial Processes ({{ processes|length }})</h1>
<div class="grid">
{% for proc in processes %}
  <div class="card">
    <h2 style="margin-top:0">{{ proc.title }}</h2>
    <p><code>{{ proc.id }}</code> <span class="badge">v{{ proc.version }}</span></p>
    {% if proc.description %}<p class="lead">{{ proc.description }}</p>{% endif %}
    <ul class="links">
    {% for lnk in proc.links %}
      <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
    {% endfor %}
    </ul>
  </div>
{% endfor %}
</div>
{% endblock %}
"#;

const PROCESS_DETAIL_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>Process: {{ title }}</h1>
<p class="lead">ID: <code>{{ id }}</code> &middot; Version: <code>{{ version }}</code></p>
{% if description %}<p>{{ description }}</p>{% endif %}
<div class="card">
  <h2>Process Description Schema</h2>
  <pre>{{ pretty_json }}</pre>
</div>
{% endblock %}
"#;

const JOBS_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>Process Jobs ({{ jobs|length }})</h1>
<div class="card">
  <table>
    <thead><tr><th>Job ID</th><th>Process</th><th>Status</th><th>Progress</th><th>Created</th></tr></thead>
    <tbody>
    {% for j in jobs %}
      <tr>
        <td><a href="{{ j.href }}"><code>{{ j.jobID }}</code></a></td>
        <td><code>{{ j.processID }}</code></td>
        <td><span class="badge">{{ j.status }}</span></td>
        <td>{{ j.progress }}%</td>
        <td>{{ j.created }}</td>
      </tr>
    {% endfor %}
    </tbody>
  </table>
</div>
{% endblock %}
"#;

const JOB_DETAIL_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>Job <code>{{ job_id }}</code></h1>
<p class="lead">Process: <code>{{ process_id }}</code> &middot; Status: <span class="badge">{{ status }}</span> &middot; Progress: {{ progress }}%</p>
<div class="card">
  <h2>Status Document</h2>
  <pre>{{ pretty_json }}</pre>
</div>
<div class="card">
  <ul class="links">
  {% for lnk in links %}
    <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
  {% endfor %}
  </ul>
</div>
{% endblock %}
"#;

const JSON_DOC_TEMPLATE: &str = r#"{% extends "base.html" %}
{% block content %}
<h1>{{ page_title }}</h1>
<div class="card">
  <pre>{{ pretty_json }}</pre>
</div>
{% if links %}
<div class="card">
  <ul class="links">
  {% for lnk in links %}
    <li><a href="{{ lnk.href }}">{{ lnk.title or lnk.rel }}</a></li>
  {% endfor %}
  </ul>
</div>
{% endif %}
{% endblock %}
"#;
