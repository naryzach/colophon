//! Small helpers over `roxmltree` (OOXML is read by local name; the namespaces never clash here).

use roxmltree::Node;

pub fn child<'a, 'b>(n: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}

pub fn children<'a, 'b>(n: Node<'a, 'b>, name: &'a str) -> impl Iterator<Item = Node<'a, 'b>> {
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == name)
}

pub fn elements<'a, 'b>(n: Node<'a, 'b>) -> impl Iterator<Item = Node<'a, 'b>> {
    n.children().filter(|c| c.is_element())
}

/// First element child (the colour inside a `solidFill`, the shape inside a `Choice`, ...).
pub fn first_element<'a, 'b>(n: Node<'a, 'b>) -> Option<Node<'a, 'b>> {
    n.children().find(|c| c.is_element())
}

pub fn name<'a>(n: Node<'a, '_>) -> &'a str {
    n.tag_name().name()
}

/// Attribute by local name, ignoring the namespace prefix (`r:id` is found as `id`).
pub fn attr<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}

pub fn attr_f64(n: Node, name: &str) -> Option<f64> {
    attr(n, name)?.trim().parse::<f64>().ok()
}

pub fn attr_bool(n: Node, name: &str) -> Option<bool> {
    match attr(n, name)?.trim() {
        "1" | "true" | "on" => Some(true),
        "0" | "false" | "off" => Some(false),
        _ => None,
    }
}

/// The `val` attribute as a number (`<a:alpha val="50000"/>`).
pub fn val(n: Node) -> Option<f64> {
    attr_f64(n, "val")
}

/// Descends through `path` (local names); `None` as soon as one step is missing.
pub fn path<'a, 'b>(mut n: Node<'a, 'b>, path: &[&str]) -> Option<Node<'a, 'b>> {
    for p in path {
        n = child(n, p)?;
    }
    Some(n)
}

/// All text inside an element.
pub fn text_of(n: Node) -> String {
    n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect()
}
