# Managed by ACpalius. Generated from state.db; manual changes are overwritten.
vcl 4.1;

# OpenResty, which serves the sites that use the cache.
backend default {
    .path = "{{ backend_socket }}";
}

# Requests with a cookie or Authorization are passed by the built-in rules,
# which run after these.
sub vcl_recv {
    if (local.socket == "probe") { return (synth(200, "Varnish")); }
{% for site in sites %}{% if !site.patterns.is_empty() %}    if (req.http.host == "{{ site.domain }}") {
{% for pattern in &site.patterns %}        if (req.url ~ "{{ pattern }}") {
            return (pass);
        }
{% endfor %}    }
{% endif %}{% endfor %}}
