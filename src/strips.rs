//! Changes files of neural networks so that the graphics card can do other things in between.
//!
//! A graphics card finishes what it was given first. A network with a large picture keeps it busy
//! for seconds, and all windows stand still. So the long steps are split into strips of the
//! picture, and each strip waits for the one before. The result is exactly the same.
//!
//! The files are protocol buffers in the format ONNX. Only what is needed here is supported.

use std::collections::{BTreeSet, HashMap};

/// The most multiplications for one strip. This takes about 50 ms on a small graphics card.
pub const MOST_WORK: usize = 25_000_000_000;

/// Numbers in ONNX for the types of attributes and tensors.
const INT64: usize = 7;
const INT: usize = 2;
const INTS: usize = 7;

fn number(mut value: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    while value > 127 {
        bytes.push((value & 127) as u8 | 128);
        value >>= 7;
    }
    bytes.push(value as u8);
    bytes
}

pub fn field(id: usize, content: &[u8]) -> Vec<u8> {
    [number(id << 3 | 2), number(content.len()), content.to_vec()].concat()
}

pub fn whole(id: usize, value: usize) -> Vec<u8> {
    [number(id << 3), number(value)].concat()
}

/// One field of a message.
struct Field<'a> {
    id: usize,
    /// If it is a number.
    value: usize,
    /// If it is something else.
    content: &'a [u8],
    /// Everything, to copy it.
    bytes: &'a [u8],
}

fn read_number(bytes: &mut &[u8]) -> Option<usize> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (first, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= ((first & 127) as u64) << shift;
        if first & 128 == 0 {
            return usize::try_from(value).ok();
        }
    }
    None
}

fn fields(mut bytes: &[u8]) -> Option<Vec<Field<'_>>> {
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let start = bytes;
        let key = read_number(&mut bytes)?;
        let (value, length) = match key & 7 {
            0 => (read_number(&mut bytes)?, 0),
            1 => (0, 8),
            2 => (0, read_number(&mut bytes)?),
            5 => (0, 4),
            _ => return None,
        };
        let (content, rest) = bytes.split_at_checked(length)?;
        bytes = rest;
        found.push(Field {
            id: key >> 3,
            value,
            content,
            bytes: &start[..start.len() - rest.len()],
        });
    }
    Some(found)
}

/// A list of numbers may be one field, or one for each.
fn numbers(fields: &[Field], id: usize) -> Option<Vec<usize>> {
    let mut found = Vec::new();
    for field in fields.iter().filter(|field| field.id == id) {
        let mut content = field.content;
        if content.is_empty() {
            found.push(field.value);
        }
        while !content.is_empty() {
            found.push(read_number(&mut content)?);
        }
    }
    Some(found)
}

fn text<'a>(fields: &[Field<'a>], id: usize) -> Option<&'a str> {
    let field = fields.iter().find(|field| field.id == id)?;
    std::str::from_utf8(field.content).ok()
}

fn node(kind: &str, inputs: &[&str], output: &str, attributes: &[u8]) -> Vec<u8> {
    let inputs = inputs.iter().map(|name| field(1, name.as_bytes()));
    let content = [
        inputs.collect::<Vec<_>>().concat(),
        field(2, output.as_bytes()),
        field(3, output.as_bytes()),
        field(4, kind.as_bytes()),
        attributes.to_vec(),
    ];
    field(1, &content.concat())
}

fn attribute(name: &str, value: usize) -> Vec<u8> {
    let content = [field(1, name.as_bytes()), whole(3, value), whole(20, INT)];
    field(5, &content.concat())
}

/// A list of whole numbers, as an input for nodes.
fn constant(name: &str, values: &[i64]) -> Vec<u8> {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    let content = [
        whole(1, values.len()),
        whole(2, INT64),
        field(8, name.as_bytes()),
        field(9, &bytes),
    ];
    field(5, &content.concat())
}

/// Splits all convolutions with more multiplications than `most_work`. `height` is that of the
/// input, which has to be a square. Returns `None` if it is not an expected file.
pub fn split(file: &[u8], mut height: usize, most_work: usize) -> Option<Vec<u8>> {
    let model = fields(file)?;
    let graph = fields(model.iter().find(|field| field.id == 7)?.content)?;
    let mut weights = HashMap::new();
    for tensor in graph.iter().filter(|field| field.id == 5) {
        let tensor = fields(tensor.content)?;
        weights.insert(text(&tensor, 8)?, numbers(&tensor, 1)?);
    }

    let mut result = Vec::with_capacity(file.len() + (1 << 16));
    let mut places = BTreeSet::from([0]);
    // The strip before, which has to be finished first.
    let mut last: Option<String> = None;
    for part in &graph {
        if part.id != 1 {
            result.extend(part.bytes);
            continue;
        }
        let parts = fields(part.content)?;
        let kind = text(&parts, 4)?;
        if kind == "Resize" {
            height *= 2;
        }
        if kind != "Conv" {
            result.extend(part.bytes);
            continue;
        }
        let inputs: Vec<&Field> = parts.iter().filter(|field| field.id == 1).collect();
        let input = std::str::from_utf8(inputs.first()?.content).ok()?;
        let weight = std::str::from_utf8(inputs.get(1)?.content).ok()?;
        let output = text(&parts, 2)?;
        let &[to, from, kernel, _] = weights.get(weight)?.as_slice() else {
            return None;
        };
        let (mut stride, mut pads) = (1, vec![0; 4]);
        let mut others = Vec::new();
        for attribute in parts.iter().filter(|field| field.id == 5) {
            let content = fields(attribute.content)?;
            match text(&content, 1)? {
                "pads" => pads = numbers(&content, 8)?,
                name => {
                    if name == "strides" {
                        stride = *numbers(&content, 8)?.first()?;
                    }
                    others.extend(attribute.bytes);
                }
            }
        }
        let &[above, left, below, right] = pads.as_slice() else {
            return None;
        };
        let rows = ((height + above + below).checked_sub(kernel)?).checked_div(stride)? + 1;
        let work = rows * rows * to * from * kernel * kernel;
        let count = work.div_ceil(most_work.max(1)).min(rows);
        if count < 2 {
            result.extend(part.bytes);
            height = rows;
            continue;
        }

        let mut strips = Vec::new();
        for i in 0..count {
            let [first, end] = [i, i + 1].map(|i| rows * i / count);
            // Where the strip starts and ends in the input, both with `above` added.
            let (from, to) = (first * stride, (end - 1) * stride + kernel);
            let start = from.saturating_sub(above);
            let stop = (to - above).min(height);
            let strip = format!("{output}/strip{i}");
            let name = |step: &str| format!("{strip}/{step}");
            places.extend([start, stop, 1, 2]);
            let mut start = format!("strips/{start}");
            if let Some(last) = &last {
                // One value of the strip before has to be read, but is multiplied with 0.
                let steps = [
                    (
                        "Slice",
                        vec![last.as_str(), "strips/first", "strips/second"],
                    ),
                    ("Cast", vec![]),
                    ("Mul", vec!["strips/0"]),
                    ("Reshape", vec!["strips/1"]),
                    ("Add", vec![start.as_str()]),
                ];
                let mut before: Option<String> = None;
                for (kind, inputs) in steps {
                    let inputs = [before.as_deref().into_iter().collect(), inputs].concat();
                    let attributes = match kind {
                        "Cast" => attribute("to", INT64),
                        _ => Vec::new(),
                    };
                    result.extend(node(kind, &inputs, &name(kind), &attributes));
                    before = Some(name(kind));
                }
                start = before?;
            }
            let stop_name = format!("strips/{stop}");
            let part_of_input = [input, &start, &stop_name, "strips/2"];
            result.extend(node("Slice", &part_of_input, &name("input"), &[]));

            let pads = [
                above.saturating_sub(from),
                left,
                (to - above).saturating_sub(height),
                right,
            ];
            let content = [
                field(1, b"pads"),
                pads.map(|pad| whole(8, pad)).concat(),
                whole(20, INTS),
            ];
            let attributes = [others.clone(), field(5, &content.concat())].concat();
            let part_of_input = name("input");
            let mut names = vec![part_of_input.as_str()];
            for input in &inputs[1..] {
                names.push(std::str::from_utf8(input.content).ok()?);
            }
            result.extend(node("Conv", &names, &strip, &attributes));
            last = Some(strip.clone());
            strips.push(strip);
        }
        let strips: Vec<&str> = strips.iter().map(String::as_str).collect();
        result.extend(node("Concat", &strips, output, &attribute("axis", 2)));
        height = rows;
    }
    result.extend(constant("strips/first", &[0; 4]));
    result.extend(constant("strips/second", &[1; 4]));
    for place in places {
        result.extend(constant(&format!("strips/{place}"), &[place as i64]));
    }

    let others = model.iter().filter(|field| field.id != 7);
    let others: Vec<u8> = others.flat_map(|field| field.bytes.to_vec()).collect();
    Some([others, field(7, &result)].concat())
}

#[cfg(test)]
mod tests {
    use ort::{environment::Environment, session::Session, value::Tensor};

    use super::*;

    const SIDE: usize = 12;

    /// Two convolutions; the second one halves the size.
    fn network() -> Vec<u8> {
        let shape = |name: &str, side: usize| {
            let sizes = [1, 1, side, side].map(|size| field(1, &whole(1, size)));
            let tensor = [whole(1, 1), field(2, &sizes.concat())].concat();
            [field(1, name.as_bytes()), field(2, &field(1, &tensor))].concat()
        };
        let list = |name: &str, values: &[usize]| {
            let values: Vec<u8> = values.iter().flat_map(|v| whole(8, *v)).collect();
            field(
                5,
                &[field(1, name.as_bytes()), values, whole(20, INTS)].concat(),
            )
        };
        let weight: Vec<u8> = (0..9_u8)
            .flat_map(|i| (f32::from(i) - 3.5).to_le_bytes())
            .collect();
        let weight = [
            [1, 1, 3, 3].map(|size| whole(1, size)).concat(),
            whole(2, 1),
            field(8, b"weight"),
            field(9, &weight),
        ];
        let first = [list("pads", &[1; 4]), list("strides", &[1; 2])].concat();
        let second = [list("pads", &[0, 0, 1, 1]), list("strides", &[2; 2])].concat();
        let graph = [
            node("Conv", &["input", "weight"], "middle", &first),
            node("Conv", &["middle", "weight"], "output", &second),
            field(2, b"graph"),
            field(5, &weight.concat()),
            field(11, &shape("input", SIDE)),
            field(12, &shape("output", SIDE / 2)),
        ];
        let version = field(8, &whole(2, 18));
        [whole(1, 8), version, field(7, &graph.concat())].concat()
    }

    fn run(environment: &Environment, network: &[u8]) -> Vec<f32> {
        let builder = Session::builder(environment).unwrap();
        let mut session = { builder }.commit_from_memory(network).unwrap();
        let input: Vec<f32> = (0..SIDE * SIDE).map(|i| (i * i % 17) as f32).collect();
        let input = Tensor::from_array(([1, 1, SIDE, SIDE], input)).unwrap();
        let output = session.run(ort::inputs!["input" => input]).unwrap();
        output[0].try_extract_tensor::<f32>().unwrap().1.to_vec()
    }

    #[test]
    fn strips_give_the_same_result() {
        let network = network();
        let environment = crate::network::load().unwrap();
        let expected = run(&environment, &network);
        assert_eq!(expected.len(), SIDE * SIDE / 4);
        // One row in each strip, several, or no strips.
        for work in [1, 400, 1 << 20] {
            let split = split(&network, SIDE, work).unwrap();
            let count = split.windows(6).filter(|bytes| *bytes == b"Concat").count();
            assert_eq!(
                count,
                if work == 1 {
                    2
                } else {
                    usize::from(work == 400)
                }
            );
            assert_eq!(run(&environment, &split), expected, "{work}");
        }
    }

    #[test]
    fn other_files_are_refused() {
        assert!(split(b"something else", SIDE, 1).is_none());
        let network = network();
        assert!(split(&network[..network.len() - 9], SIDE, 1).is_none());
    }
}
