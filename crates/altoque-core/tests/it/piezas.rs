//! Piezas sueltas: nombres, planes de recepción, tramas, códigos, almacenes de datos y anuncios.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use altoque_core::discovery::code::{self, ConnectionCode};
use altoque_core::discovery::{Advert, DiscoveryHandler, DiscoveryService, Hint, Packet, network};
use altoque_core::pairing::compute_code;
use altoque_core::paths::AppPaths;
use altoque_core::protocol::messages::{ErrorMessage, FileResult, Hello, Offer, OfferFile, caps, purposes};
use altoque_core::protocol::{FrameReader, FrameType, FrameWriter, bind};
use altoque_core::secure_file::Stored;
use altoque_core::security::{
    DeviceIdentity, FilePermissions, Sealer, SecretProtector, base32, default_protector, keys, random_bytes, visuals,
};
use altoque_core::storage::{ConflictPolicy, ContactGroup, SettingsStore, TrustStore, TrustedPeer, groups};
use altoque_core::transfer::names::Rules;
use altoque_core::transfer::{PlannedFile, ReceivePlan, kinds, names, origin};
use altoque_core::{Agent, AgentOptions, Error, codes, info, text};
use chrono::{DateTime, TimeDelta};
use tempfile::tempdir;

fn new_id() -> String {
    keys::device_id(&random_bytes::<91>())
}

// ── Nombres ─────────────────────────────────────────────────────────────────────

#[test]
fn acepta_rutas_normales() {
    for path in [
        "Render_final.mp4",
        "Proyecto/notas.txt",
        "Fotos 2026/Día 1/IMG_0001.JPG",
        "a.b.c",
        "consola.txt/x",
        "日本語/ファイル.txt",
    ] {
        let clean = names::validate(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert!(!clean.had_hidden);
        assert_eq!(clean.components.join("/"), path);
    }
}

#[test]
fn rechaza_rutas_peligrosas() {
    let bad = [
        "../../Inicio/malo.exe",
        "a/../../b",
        "./a",
        "/etc/passwd",
        "C:/Windows/system32/x.dll",
        "C:x.txt",
        "//server/share/x",
        "a\\..\\b",
        "a//b",
        "a/",
        "",
        "file.txt:Zone.Identifier",
        "CON",
        "con.txt",
        "Carpeta/NUL.log",
        "COM1",
        "lpt9.tar.gz",
        "COM¹",
        "conout$",
        "CON .txt",
        "termina.",
        "termina ",
        "pregunta?.txt",
        "estrella*.txt",
        "tub|o.txt",
        "menor<.txt",
        "comillas\".txt",
        "nulo\0.txt",
        "salto\nlinea.txt",
        "tab\t.txt",
        "del\u{7f}.txt",
        "c1\u{85}.txt",
        "parcial.altoque-part",
        "\u{202e}",
    ];
    for path in bad {
        assert!(names::validate(path).is_err(), "aceptó {path:?}");
    }
    // Parecidos a los reservados, pero válidos.
    for path in ["COM10", "COM", "console.txt", "nulo.txt", "LPTX"] {
        assert!(names::validate(path).is_ok(), "rechazó {path:?}");
    }
}

#[test]
fn quita_los_controles_de_direccion_y_lo_senala() {
    // Con el control de dirección se ve como "factura_exe.pdf", pero es un programa.
    let clean = names::validate("factura_\u{202E}fdp.exe").unwrap();
    assert!(clean.had_hidden);
    assert_eq!(clean.components, ["factura_fdp.exe"]);
    assert!(kinds::is_dangerous(&clean.components[0]));
}

#[test]
fn limites_de_largo_y_profundidad() {
    assert!(names::validate(&"a".repeat(256)).is_err());
    assert!(names::validate(&"a".repeat(255)).is_ok());
    // 128 letras de 2 bytes en UTF-8 = 256 bytes.
    assert!(names::validate(&"ñ".repeat(128)).is_err());
    assert!(names::validate(&vec!["d"; 65].join("/")).is_err());
    assert!(names::validate(&vec!["d"; 64].join("/")).is_ok());
}

#[test]
fn arregla_los_nombres_que_el_sistema_no_admite() {
    let cases = [
        ("Captura 10:30.png", "Captura 10_30.png", "Captura 10:30.png"),
        ("¿Qué pasó?.txt", "¿Qué pasó_.txt", "¿Qué pasó?.txt"),
        ("Carpeta./notas. ", "Carpeta/notas", "Carpeta./notas. "),
        ("Dudas/CON.txt", "Dudas/_CON.txt", "Dudas/CON.txt"),
        ("lpt1", "_lpt1", "lpt1"),
        ("...", "_", "..."),
        ("nota.txt:Zone.Identifier", "nota.txt_Zone.Identifier", "nota.txt:Zone.Identifier"),
        ("C:/x.dll", "C_/x.dll", "C:/x.dll"),
        ("a\\..\\b", "a_.._b", "a_.._b"),
        ("salto\nlinea.txt", "salto_linea.txt", "salto_linea.txt"),
        ("foto.altoque-part", "foto.altoque-part_", "foto.altoque-part_"),
        ("Cafe\u{301}.txt", "Café.txt", "Café.txt"),
        ("\u{202e}", "_", "_"),
    ];
    for (path, windows, linux) in cases {
        for (rules, expected) in
            [(Rules::WINDOWS, windows), (Rules::ANDROID, windows), (Rules::MACOS, linux), (Rules::LINUX, linux)]
        {
            let clean = names::repair(path, rules).unwrap();
            assert_eq!(clean.components.join("/"), expected, "{path:?}");
            assert_eq!(clean.had_hidden, path.contains('\u{202e}'));
        }
        assert!(names::validate(windows).is_ok(), "{windows:?}");
    }
}

#[test]
fn lo_que_sale_de_la_carpeta_no_se_arregla() {
    let deep = vec!["d"; 65].join("/");
    let far = format!("{}x", "carpeta/".repeat(600));
    for path in [
        "",
        "..",
        "../../Inicio/malo.exe",
        "a/../../b",
        "./a",
        "/etc/passwd",
        "//server/share/x",
        "a//b",
        "a/",
        ".\u{202e}./x",
        &deep,
        &far,
    ] {
        for rules in [Rules::WINDOWS, Rules::ANDROID, Rules::MACOS, Rules::LINUX, Rules::of_older("windows")] {
            assert!(names::repair(path, rules).is_err(), "aceptó {path:?}");
        }
    }
}

#[test]
fn acorta_los_nombres_larguisimos_sin_tocar_la_extension() {
    let name = format!("{}.jpeg", "ñ".repeat(300));
    let fixed = |rules| names::repair(&name, rules).unwrap().components.remove(0);
    assert_eq!(fixed(Rules::WINDOWS).encode_utf16().count(), 255);
    assert_eq!(fixed(Rules::LINUX).len(), 255);
    // A una versión anterior le tiene que caber también su archivo temporal.
    assert_eq!(fixed(Rules::of_older("windows")).len(), 231);
    for rules in [Rules::WINDOWS, Rules::LINUX, Rules::of_older("linux")] {
        assert!(fixed(rules).ends_with("ñ.jpeg"));
    }
    // Tras el punto de una frase no hay ninguna extensión.
    let phrase = format!("Lista. {}", "muy larga ".repeat(40));
    assert_eq!(names::repair(&phrase, Rules::WINDOWS).unwrap().components[0], phrase[..255].trim_end());
    // El temporal de uno que ya ocupa todo el largo también cabe, y el de otro que empieza igual es otro.
    let (one, other) = (format!("{}1", "a".repeat(254)), format!("{}2", "a".repeat(254)));
    let temporary = |name: &str| names::temporary(name, ".abcdefghij.altoque-part");
    assert_eq!(temporary(&one).len(), 255);
    assert_ne!(temporary(&one), temporary(&other));
    assert!(temporary(&one).ends_with(".abcdefghij.altoque-part"));
    assert_eq!(temporary("foto.jpg"), "foto.jpg.abcdefghij.altoque-part");
    assert_eq!(names::numbered(&one, 1, true).len(), 255);
}

#[test]
fn dos_archivos_nunca_acaban_con_el_mismo_nombre() {
    let fixed = |files: &[&str], dirs: &[&str], rules| {
        let (files, dirs) = names::repair_all(files, dirs, rules).unwrap();
        files.into_iter().map(|f| f.components).chain(dirs).map(|parts| parts.join("/")).collect::<Vec<_>>()
    };
    let twins = ["Foto.jpg", "foto.JPG", "Foto.jpg"];
    assert_eq!(fixed(&twins, &[], Rules::WINDOWS), ["Foto.jpg", "foto (2).JPG", "Foto (3).jpg"]);
    assert_eq!(fixed(&twins, &[], Rules::LINUX), ["Foto.jpg", "foto.JPG", "Foto (2).jpg"]);
    // Tampoco se pisa el nombre que otro ya traía.
    let taken = ["a:b.txt", "a?b.txt", "a_b (2).txt"];
    assert_eq!(fixed(&taken, &[], Rules::WINDOWS), ["a_b.txt", "a_b (3).txt", "a_b (2).txt"]);
    // Un archivo no puede llamarse como una carpeta. Las carpetas que quedan iguales son una sola.
    assert_eq!(fixed(&["x", "x/y", "X./z"], &["w"], Rules::WINDOWS), ["x (2)", "x/y", "X/z", "w"]);
    assert_eq!(fixed(&["w"], &["W"], Rules::WINDOWS), ["w (2)", "W"]);
    assert!(names::repair_all(&["bien.txt", "../mal.txt"], &[], Rules::WINDOWS).is_err());
}

#[test]
fn normaliza_a_nfc() {
    assert_eq!(names::validate("Cafe\u{301}.txt").unwrap().components, ["Café.txt"]);
}

#[test]
fn la_union_queda_dentro_de_la_raiz() {
    let root = std::env::temp_dir().join("altoque-root");
    let combined = names::combine(&root, &["a".into(), "b.txt".into()]).unwrap();
    assert!(names::is_inside(&root, &combined));
    assert!(!names::is_inside(&root, &root));
    assert!(!names::is_inside(&root, &std::env::temp_dir().join("altoque-root-otro").join("x")));
    assert!(names::combine(&root, &["..".into(), "x".into()]).is_none());
}

#[test]
fn dobles_extensiones_enganosas() {
    for (name, expected) in
        [("factura.pdf.exe", true), ("fotos.jpg.scr", true), ("instalador.exe", false), ("informe.pdf", false)]
    {
        assert_eq!(kinds::has_misleading_extension(name), expected, "{name}");
    }
}

#[test]
fn nombres_numerados() {
    assert_eq!(names::numbered("foto.jpg", 1, true), "foto (1).jpg");
    assert_eq!(names::numbered("archivo.tar.gz", 2, true), "archivo.tar (2).gz");
    assert_eq!(names::numbered("LEEME", 1, true), "LEEME (1)");
    assert_eq!(names::numbered(".env", 1, true), ".env (1)");
    assert_eq!(names::numbered("v1.2", 1, false), "v1.2 (1)");
}

// ── Plan de recepción ───────────────────────────────────────────────────────────

fn offer(files: &[(&str, &str, i64)]) -> Offer {
    Offer {
        session_id: base32::encode(&[0; 16]),
        files: files
            .iter()
            .map(|(id, path, size)| OfferFile {
                file_id: (*id).into(),
                path: (*path).into(),
                size: *size,
                modified: None,
                created: None,
                mime: None,
                executable: false,
            })
            .collect(),
        dirs: None,
        total_size: files.iter().map(|f| f.2).sum(),
        message: None,
        resume: None,
    }
}

fn plan(files: &[(&str, &str, i64)], root: &std::path::Path, policy: ConflictPolicy) -> Result<ReceivePlan, Error> {
    ReceivePlan::build(&offer(files), root, policy, Rules::WINDOWS)
}

fn assert_bad_manifest(result: Result<ReceivePlan, Error>) {
    assert_eq!(result.expect_err("debía rechazarse").to_code(), codes::BAD_MANIFEST);
}

#[test]
fn el_plan_queda_dentro_de_la_carpeta() {
    let dir = tempdir().unwrap();
    let plan = plan(&[("1", "Proyecto/a.txt", 3), ("2", "Proyecto/sub/b.bin", 5)], dir.path(), ConflictPolicy::Rename).unwrap();
    assert_eq!(plan.files.len(), 2);
    assert!(plan.files.iter().all(|f| names::is_inside(dir.path(), &f.final_path)));
    assert_eq!(plan.accepted_bytes(), 8);
    assert_eq!(plan.destination(), plan.root.join("Proyecto"));
}

#[test]
fn ni_ids_ni_rutas_repetidas() {
    let dir = tempdir().unwrap();
    // Mismo identificador o misma ruta: la lección de CVE-2024-10668.
    assert_bad_manifest(plan(&[("1", "a.txt", 1), ("1", "b.txt", 1)], dir.path(), ConflictPolicy::Rename));
    for policy in [ConflictPolicy::Rename, ConflictPolicy::Skip] {
        let files = [("1", "a.txt", 1), ("2", "A.TXT", 1), ("3", "b", 1), ("4", "b/c", 1), ("5", "d:e", 1), ("6", "d?e", 1)];
        let plan = plan(&files, dir.path(), policy).unwrap();
        let paths: Vec<_> = plan.files.iter().map(PlannedFile::display_path).collect();
        assert_eq!(paths, ["a.txt", "A (2).TXT", "b (2)", "b/c", "d_e", "d_e (2)"]);
    }
}

/// Las reglas se miran con el nombre que va a tener: al arreglarlo puede quedar siendo un programa.
#[test]
fn un_nombre_arreglado_se_juzga_por_como_queda() {
    let dir = tempdir().unwrap();
    let plan = plan(&[("1", "juego.exe.", 1), ("2", "foto.jpg:juego.exe", 1)], dir.path(), ConflictPolicy::Rename).unwrap();
    assert_eq!(plan.files.iter().map(PlannedFile::name).collect::<Vec<_>>(), ["juego.exe", "foto.jpg_juego.exe"]);
    assert!(plan.files.iter().all(|f| f.dangerous));
}

#[test]
fn rechaza_tamanos_y_ids_incoherentes() {
    let dir = tempdir().unwrap();
    let mut wrong_total = offer(&[("1", "a.txt", 10)]);
    wrong_total.total_size = 5;
    assert_bad_manifest(ReceivePlan::build(&wrong_total, dir.path(), ConflictPolicy::Rename, Rules::WINDOWS));
    for file in [("1", "a.txt", -1), ("X/../1", "a.txt", 1), ("1", "../a.txt", 1), ("1", "a.txt", i64::MAX)] {
        assert_bad_manifest(plan(&[file], dir.path(), ConflictPolicy::Rename));
    }
    assert_bad_manifest(plan(&[], dir.path(), ConflictPolicy::Rename));
}

#[test]
fn renombra_el_primer_nivel_si_ya_existe() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("foto.jpg"), "x").unwrap();
    std::fs::create_dir(dir.path().join("Proyecto")).unwrap();
    let plan = plan(&[("1", "foto.jpg", 1), ("2", "Proyecto/a.txt", 1)], dir.path(), ConflictPolicy::Rename).unwrap();
    assert_eq!(plan.files[0].name(), "foto (1).jpg");
    assert_eq!(plan.files[1].display_path(), "Proyecto (1)/a.txt");
}

#[test]
fn la_politica_de_omitir_marca_los_que_ya_estan() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("foto.jpg"), "x").unwrap();
    let plan = plan(&[("1", "foto.jpg", 1), ("2", "otra.jpg", 4)], dir.path(), ConflictPolicy::Skip).unwrap();
    assert!(plan.files[0].skip && !plan.files[1].skip);
    assert_eq!(plan.accepted_bytes(), 4);
}

#[test]
fn senala_lo_peligroso_y_lo_enganoso() {
    let dir = tempdir().unwrap();
    let files = [("1", "instalador.exe", 1), ("2", "factura.pdf.exe", 1), ("3", "nota\u{202e}txt.exe", 1), ("4", "foto.png", 1)];
    let plan = plan(&files, dir.path(), ConflictPolicy::Rename).unwrap();
    let flags: Vec<_> = plan.files.iter().map(|f| (f.dangerous, f.misleading)).collect();
    assert_eq!(flags, [(true, false), (true, true), (true, true), (false, false)]);
    assert!(plan.has_dangerous());
    // Lo que hace algo con solo abrirlo, aunque no parezca un programa. Windows esconde el último de estos finales.
    let quiet = ["oficina.rdp", "tema.themepack", "ventas.iqy", "extra.XLAM", "a.py.PYZ", "red.mobileconfig", "ir.inetloc"];
    for name in quiet.into_iter().chain(["informe.{3050F4D8-98B5-11CF-BB82-00AA00BDCE0B}"]) {
        assert!(kinds::is_dangerous(name), "{name}");
    }
    assert!(!["informe.pdf", "cuentas.xlsx", "página.html", "{notas}.txt"].into_iter().any(kinds::is_dangerous));
}

// ── Protocolo ───────────────────────────────────────────────────────────────────

const SHORT: Duration = Duration::from_secs(1);

#[tokio::test]
async fn las_tramas_van_y_vuelven() {
    let mut bytes = Vec::new();
    let mut writer = FrameWriter(&mut bytes);
    writer.send(FrameType::Error, &ErrorMessage { code: "E_TEST".into(), message: Some("hola".into()) }).await.unwrap();
    writer.write(&[0, 0, 0, 3, FrameType::Chunk as u8, 1, 2, 3]).await.unwrap();
    let mut reader = FrameReader::new(&bytes[..]);
    let first = reader.read(SHORT).await.unwrap();
    assert_eq!((first.kind, first.parse::<ErrorMessage>().unwrap().code.as_str()), (FrameType::Error, "E_TEST"));
    let second = reader.read(SHORT).await.unwrap();
    assert_eq!((second.kind, &second.payload[..]), (FrameType::Chunk, &[1, 2, 3][..]));
    assert!(reader.read_or_end(SHORT).await.unwrap().is_none());
}

#[tokio::test]
async fn rechaza_tramas_desconocidas_o_enormes() {
    let frame = |length: u32, kind: u8, extra: usize| [&length.to_be_bytes()[..], &[kind], &vec![0; extra]].concat();
    for (bytes, protocol) in [
        (frame(0, 99, 0), true),
        (frame(16 << 20, FrameType::Hello as u8, 0), true),
        (frame(10, FrameType::Chunk as u8, 2), false),
    ] {
        let error = FrameReader::new(&bytes[..]).read(SHORT).await.expect_err("debía fallar");
        assert_eq!(matches!(error, Error::Protocol(_)), protocol, "{error:?}");
        assert!(protocol || matches!(error, Error::Closed), "{error:?}");
    }
}

#[tokio::test]
async fn el_json_es_estricto() {
    let parse = async |json: &str| {
        let bytes = [&(json.len() as u32).to_be_bytes()[..], &[FrameType::FileResult as u8], json.as_bytes()].concat();
        FrameReader::new(&bytes[..]).read(SHORT).await.unwrap().parse::<FileResult>()
    };
    assert!(parse(r#"{"fileId":"1","ok":true}"#).await.unwrap().ok);
    for bad in [r#"{"fileId":"1","ok":true,"admin":true}"#, r#"{"ok":true}"#, r#"{"fileId":null,"ok":true}"#] {
        assert!(matches!(parse(bad).await, Err(Error::Protocol(_))), "{bad}");
    }
}

/// Al dejar de recibir y volver, aunque siga abierta una conexión que entró por él: un firewall puede dejar pasar solo ese.
#[tokio::test]
async fn se_vuelve_a_escuchar_en_el_mismo_puerto() {
    let everywhere = Ipv4Addr::UNSPECIFIED.into();
    let listener = bind(everywhere, 0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let _open = tokio::try_join!(tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)), listener.accept()).unwrap();
    assert!(bind(everywhere, port).is_err());
    drop(listener);
    bind(everywhere, port).unwrap();
}

#[test]
fn base32_de_la_rfc_4648() {
    assert_eq!(base32::encode(b"f"), "my");
    assert_eq!(base32::encode(b"foobar"), "mzxw6ytboi");
}

#[test]
fn codigo_de_conexion_con_el_puerto_normal() {
    let mut print = [0; 32];
    print[..2].copy_from_slice(&[0xAB, 0xCD]);
    let addr: SocketAddrV4 = format!("192.168.1.42:{}", info::DEFAULT_TCP_PORT).parse().unwrap();
    let code = code::create(addr, &print);
    assert_eq!((code.len(), code.as_bytes()[4]), (9, b'-'));
    let parsed = ConnectionCode::parse(&code.to_lowercase().replace('-', " ")).unwrap();
    assert_eq!(parsed.addr, addr);
    assert!(parsed.matches(&print));
    print[0] = 0;
    assert!(!parsed.matches(&print));
}

#[test]
fn codigo_de_conexion_con_otro_puerto_y_letras_confusas() {
    let mut print = [0; 32];
    print[..2].copy_from_slice(&[0x12, 0x34]);
    let addr: SocketAddrV4 = "10.0.0.7:50001".parse().unwrap();
    let code = code::create(addr, &print);
    assert_eq!(code.len(), 14);
    let parsed = ConnectionCode::parse(&code.replace('0', "O").replace('1', "l")).unwrap();
    assert_eq!(parsed.addr, addr);
    assert!(parsed.matches(&print));
    assert!(ConnectionCode::parse("ABC").is_none());
    assert!(ConnectionCode::parse("ABCD-EFGU").is_none());
}

#[test]
fn el_codigo_de_emparejamiento_depende_de_todo() {
    let a: [u8; 32] = std::array::from_fn(|i| i as u8);
    let b: [u8; 32] = std::array::from_fn(|i| 255 - i as u8);
    let (mut na, mut nb) = ([0; 32], [0; 32]);
    na[0] = 7;
    nb[0] = 9;
    let code = compute_code(&a, &b, &na, &nb);
    assert_eq!(code.len(), 7);
    assert!(code.bytes().enumerate().all(|(i, c)| if i == 3 { c == b' ' } else { c.is_ascii_digit() }));
    // Una huella distinta (alguien en medio) cambia el código, y también intercambiar los papeles.
    let mut middle = b;
    middle[5] ^= 1;
    assert_ne!(code, compute_code(&a, &middle, &na, &nb));
    assert_ne!(code, compute_code(&a, &b, &nb, &na));
}

#[test]
fn los_anuncios_se_leen_con_rigor() {
    let id = base32::encode(&[0; 16]);
    let parse = |json: String| Packet::parse(json.as_bytes());
    let announce = |fields: &str| parse(format!(r#"{{"app":"altoque","v":1,"t":"announce","n":"abc",{fields}}}"#));
    assert_eq!(
        announce(&format!(r#""id":"{id}","port":45831,"alias":"Laura","av":"rana""#)).unwrap().av.as_deref(),
        Some("rana")
    );
    assert!(announce(r#""id":"no-es-id","port":45831"#).is_none());
    assert!(announce(&format!(r#""id":"{id}","port":0"#)).is_none());
    assert!(announce(&format!(r#""id":"{id}""#)).is_none());
    assert!(announce(&format!("\"id\":\"{id}\",\"port\":1,\"alias\":\"PC\u{202e}de Andrés\"")).is_none());
    assert!(announce(&format!(r#""id":"{id}","port":1,"av":"Rana!""#)).is_none());
    assert!(parse(format!(r#"{{"app":"localsend","v":1,"t":"announce","id":"{id}","port":1,"n":"abc"}}"#)).is_none());
    assert!(Packet::parse(&[b' '; 2000]).is_none());
    assert!(Packet::parse(b"{").is_none());
}

#[test]
fn el_avatar_el_puerto_y_la_hora_viajan_en_las_capacidades() {
    let now = DateTime::from_timestamp_millis(1_790_000_000_123).unwrap();
    let with = caps::for_hello(Some("gato"), Some(45832), now);
    assert!(with.iter().any(|c| c == "burst"));
    assert_eq!(caps::avatar_of(&with).as_deref(), Some("gato"));
    assert_eq!(caps::port_of(&with), Some(45832));
    for nothing in ["port:0", "port:", "port:70000", "port:-1", "puerto:45831"] {
        assert_eq!(caps::port_of(&[nothing.into()]), None);
    }
    assert_eq!(caps::clock_of(&with), Some(now));
    for nothing in ["now:", "now:ayer", "now:9223372036854775807", "now"] {
        assert_eq!(caps::clock_of(&[nothing.into()]), None);
    }
    for avatar in [None, Some("../../x")] {
        let plain = caps::for_hello(avatar, None, now);
        assert_eq!(plain[..plain.len() - 1], caps::LOCAL);
        assert_eq!(plain.last().unwrap(), "now:1790000000123");
    }
    let hello = |caps| Hello {
        v: info::PROTOCOL_VERSION,
        purpose: purposes::LINK.into(),
        alias: "Ana".into(),
        os: "android".into(),
        app_version: "0.3.0".into(),
        caps,
    };
    assert_eq!(hello(with).clock_gap(now + TimeDelta::seconds(90)), TimeDelta::seconds(90));
    assert_eq!(hello(Vec::new()).clock_gap(now), TimeDelta::zero(), "la 0.2.2 no dice qué hora tiene");
    assert!(caps::avatar_of(&["av:GATO".into()]).is_none());
    assert!(caps::avatar_of(&[format!("av:{}", "a".repeat(40))]).is_none());
    assert!(text::clean_avatar("a").is_none());
    assert_eq!(text::clean_avatar("pinguino").as_deref(), Some("pinguino"));
}

#[test]
fn los_nombres_visibles_se_limpian() {
    assert_eq!(text::clean_alias("  PC de\u{202e} Andrés \n").as_deref(), Some("PC de Andrés"));
    assert!(text::clean_alias("\u{200b}\u{202e}").is_none());
    assert_eq!(text::clean_alias(&"x".repeat(100)).unwrap().len(), 40);
}

// ── Identidad y datos ───────────────────────────────────────────────────────────

#[test]
fn la_identidad_sale_de_la_clave_y_se_conserva() {
    let (a, b) = (DeviceIdentity::generate(), DeviceIdentity::generate());
    assert!(keys::is_valid_device_id(&a.device_id));
    assert_ne!(a.device_id, b.device_id);
    assert_eq!(a.device_id, keys::device_id(&a.public_key));
    assert!(keys::is_acceptable(&a.public_key));
    let color = visuals::color_hex(&a.device_id);
    assert!(color.len() == 7 && color.starts_with('#'), "{color}");

    let protectors: [Arc<dyn SecretProtector>; 2] = [Arc::new(FilePermissions), default_protector()];
    for protector in protectors {
        let dir = tempdir().unwrap();
        let paths = AppPaths::create(dir.path(), false).unwrap();
        assert!(matches!(DeviceIdentity::load(&paths, &*protector).unwrap(), Stored::Missing));
        a.save(&paths, &*protector).unwrap();
        let Stored::Good(again) = DeviceIdentity::load(&paths, &*protector).unwrap() else { panic!("no se abrió") };
        assert_eq!(again.device_id, a.device_id);
    }
}

#[test]
fn el_protector_del_sistema_detecta_cambios() {
    let protector = default_protector();
    let secret = random_bytes::<64>();
    let mut stored = protector.protect(&secret).unwrap();
    assert_eq!(protector.unprotect(&stored).as_deref(), Some(&secret[..]));
    if cfg!(windows) {
        assert!(!stored.windows(16).any(|w| secret.windows(16).any(|s| s == w)), "el secreto quedó a la vista");
        *stored.last_mut().unwrap() ^= 0xFF;
        assert!(protector.unprotect(&stored).is_none());
    }
}

#[test]
fn el_sello_detecta_cambios() {
    let sealer = Sealer::from_key([0; 32]);
    let sealed = sealer.seal(r#"{"alias":"Laura"}"#.into());
    assert_eq!(sealer.unseal(&sealed).as_deref(), Some(r#"{"alias":"Laura"}"#));
    assert!(sealer.unseal(&sealed.replace("Laura", "Mallory")).is_none());
    assert!(Sealer::from_key([1; 32]).unseal(&sealed).is_none());
    assert!(sealer.unseal("no es json").is_none());
}

fn friend(identity: &DeviceIdentity, alias: &str) -> TrustedPeer {
    TrustedPeer {
        device_id: identity.device_id.clone(),
        public_key: identity.public_key.clone(),
        alias: alias.into(),
        local_name: None,
        os: None,
        avatar: None,
        portrait: None,
        paired_at: chrono::Utc::now(),
        auto_accept: true,
        favorite: false,
    }
}

#[test]
fn la_confianza_fija_la_clave_y_descarta_un_archivo_alterado() {
    let dir = tempdir().unwrap();
    let paths = AppPaths::create(dir.path(), false).unwrap();
    let load = || TrustStore::load(&paths, Sealer::from_key([7; 32])).unwrap();
    let (peer, impostor) = (DeviceIdentity::generate(), DeviceIdentity::generate());
    let store = load();
    store.add_or_replace(friend(&peer, "Andrés")).unwrap();
    assert!(store.is_trusted_key(&peer.public_key));
    assert!(!store.is_trusted_key(&impostor.public_key));

    let reloaded = load();
    assert!(!reloaded.was_tampered);
    assert_eq!(reloaded.all().len(), 1);

    // Volver a emparejar respeta que se haya apagado "recibir sin preguntar".
    reloaded.update(&peer.device_id, |p| p.auto_accept = false).unwrap();
    reloaded.add_or_replace(friend(&peer, "Andrés")).unwrap();
    assert!(!reloaded.find(&peer.device_id).unwrap().auto_accept);

    // Alguien edita el archivo a mano: vale la copia. Si edita también la copia, nada.
    let edit = |file: PathBuf| {
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(raw.contains("Andr"));
        std::fs::write(&file, raw.replace("Andr", "Mall")).unwrap();
    };
    edit(paths.trust_file());
    let recovered = load();
    assert!(!recovered.was_tampered);
    assert_eq!(recovered.all()[0].alias, "Andrés");
    edit(paths.trust_file());
    edit(paths.config_dir.join("backup/trust.json"));
    let tampered = load();
    assert!(tampered.was_tampered);
    assert!(tampered.all().is_empty());
}

#[test]
fn grupos_se_crean_renombran_archivan_y_borran() {
    let (laura, andres) = (new_id(), new_id());
    let mut list = Vec::new();
    let id = groups::create(&mut list, "  Oficina  ", [laura.clone(), laura.clone(), "no-es-un-id".into()]).unwrap();
    assert_eq!((list[0].name.as_str(), &list[0].members[..]), ("Oficina", std::slice::from_ref(&laura)));
    for _ in 0..2 {
        groups::edit(&mut list, &id, |g| g.members.push(andres.clone()));
    }
    assert_eq!(list[0].members, [laura.clone(), andres.clone()]);
    groups::edit(&mut list, &id, |g| g.name = "Equipo de diseño".into());
    groups::edit(&mut list, &id, |g| g.name = "   ".into());
    assert_eq!(list[0].name, "Equipo de diseño");
    groups::edit(&mut list, &id, |g| {
        g.archived = true;
        g.members.retain(|m| *m != laura);
    });
    assert!(list[0].archived);
    assert_eq!(list[0].members, [andres]);
    assert!(!groups::edit(&mut list, "otro", |_| {}));
}

#[test]
fn quien_se_va_sale_de_los_grupos_y_quien_reinstala_conserva_su_lugar() {
    let (keep, gone, back) = (new_id(), new_id(), new_id());
    let mut list = Vec::new();
    groups::create(&mut list, "A", [keep.clone(), gone.clone()]).unwrap();
    groups::create(&mut list, "B", [gone.clone()]).unwrap();
    groups::replace_member(&mut list, &gone, &back);
    assert_eq!(list[0].members, [keep.clone(), back.clone()]);
    groups::prune(&mut list, |id| id == keep);
    assert_eq!(list[0].members, [keep]);
    assert!(list[1].members.is_empty());
}

#[test]
fn nombres_malos_y_demasiados_grupos() {
    let mut list = Vec::new();
    assert!(groups::create(&mut list, "\u{202e}\u{200b}", []).is_none());
    groups::create(&mut list, &"x".repeat(100), []).unwrap();
    assert_eq!(list[0].name.len(), groups::MAX_NAME);
    while list.len() < groups::MAX_GROUPS {
        let name = format!("G{}", list.len());
        groups::create(&mut list, &name, []).unwrap();
    }
    assert!(groups::create(&mut list, "Uno más", []).is_none());
}

#[test]
fn los_grupos_se_guardan_en_los_ajustes_y_se_limpian_al_leer() {
    let dir = tempdir().unwrap();
    let paths = AppPaths::create(dir.path(), false).unwrap();
    let load = || SettingsStore::load(&paths, Sealer::from_key([7; 32])).unwrap();
    let laura = new_id();
    let mut list = Vec::new();
    groups::create(&mut list, "Oficina", [laura.clone()]).unwrap();
    list.push(ContactGroup { id: "no-es-un-id".into(), name: "Roto".into(), members: vec![], archived: false });
    load().update(|s| s.contact_groups = Some(list)).unwrap();
    let saved = load().current();
    assert_eq!(saved.groups().len(), 1);
    assert_eq!((saved.groups()[0].name.as_str(), &saved.groups()[0].members[..]), ("Oficina", &[laura][..]));
}

#[test]
fn lo_recibido_lleva_la_marca_de_internet() {
    if cfg!(windows) {
        let dir = tempdir().unwrap();
        let file = dir.path().join("instalador.exe");
        std::fs::write(&file, "MZ").unwrap();
        origin::mark(&file, "prueba");
        let zone = std::fs::read_to_string(dir.path().join("instalador.exe:Zone.Identifier")).unwrap();
        assert!(zone.contains("ZoneId=3"));
    }
}

// ── Descubrimiento ──────────────────────────────────────────────────────────────

struct Radar {
    port: u16,
    alias: Option<&'static str>,
    hidden: AtomicBool,
    hints: std::sync::Mutex<Vec<Hint>>,
    byes: std::sync::Mutex<Vec<String>>,
}

impl Radar {
    fn new(port: u16, alias: Option<&'static str>) -> Arc<Self> {
        Arc::new(Self { port, alias, hidden: Default::default(), hints: Default::default(), byes: Default::default() })
    }

    fn find(&self, id: &str) -> Option<Hint> {
        self.hints.lock().unwrap().iter().find(|h| h.device_id == id).cloned()
    }
}

impl DiscoveryHandler for Radar {
    fn advert(&self) -> Option<Advert> {
        let shown = !self.hidden.load(Ordering::Relaxed);
        shown.then(|| Advert { port: self.port, alias: self.alias.map(Into::into), ..Advert::default() })
    }

    fn exclude_virtual(&self) -> bool {
        false
    }

    fn on_hint(&self, hint: Hint) {
        self.hints.lock().unwrap().push(hint);
    }

    fn on_bye(&self, device_id: &str) {
        self.byes.lock().unwrap().push(device_id.into());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dos_equipos_se_encuentran() {
    network::stay_here();
    let port = 47_000 + u16::from(random_bytes::<1>()[0]);
    let (id_a, id_b) = (new_id(), new_id());
    let (on_a, on_b) = (Radar::new(1111, Some("Laura")), Radar::new(2222, None));
    let a = DiscoveryService::start(&id_a, port, on_a.clone()).unwrap();
    let b = DiscoveryService::start(&id_b, port, on_b.clone()).unwrap();
    b.query();
    super::comun::until("Andrés ve a Laura", || on_b.find(&id_a).is_some()).await;
    a.query();
    super::comun::until("Laura ve a Andrés", || on_a.find(&id_b).is_some()).await;
    let laura = on_b.find(&id_a).unwrap();
    assert_eq!((laura.alias.as_deref(), laura.addr.port()), (Some("Laura"), 1111));
    let andres = on_a.find(&id_b).unwrap();
    assert_eq!((andres.alias, andres.addr.port()), (None, 2222));
    a.stop();
    super::comun::until("Laura se despide", || on_b.byes.lock().unwrap().contains(&id_a)).await;
}

/// El servidor y la app pueden estar en la misma computadora y en el mismo puerto: quien llega después también oye las
/// respuestas a lo que pregunta, sin esperar a que los demás vuelvan a anunciarse.
#[tokio::test(flavor = "multi_thread")]
async fn dos_programas_comparten_el_puerto() {
    network::stay_here();
    let port = 47_600 + u16::from(random_bytes::<1>()[0]);
    let (id_a, id_b) = (new_id(), new_id());
    let (first, second) = (Radar::new(1111, None), Radar::new(2222, None));
    first.hidden.store(true, Ordering::Relaxed);
    let _first = DiscoveryService::start(&id_a, port, first.clone()).unwrap();
    // Mientras se anuncia al empezar no se le ve, y no vuelve a hacerlo antes de 30 s: solo queda que conteste.
    tokio::time::sleep(Duration::from_millis(4500)).await;
    first.hidden.store(false, Ordering::Relaxed);
    let _second = DiscoveryService::start(&id_b, port, second.clone()).unwrap();
    let started = Instant::now();
    super::comun::until("contesta", || second.find(&id_a).is_some()).await;
    assert!(started.elapsed() < Duration::from_secs(20), "tardó {:?}", started.elapsed());
}

/// Al cerrar la app los demás dejan de verla enseguida: se despide antes de dejar de escuchar.
#[tokio::test(flavor = "multi_thread")]
async fn al_cerrar_se_despide() {
    network::stay_here();
    let port = 47_300 + u16::from(random_bytes::<1>()[0]);
    let radar = Radar::new(3333, None);
    let _watching = DiscoveryService::start(&new_id(), port, radar.clone()).unwrap();
    let dir = tempdir().unwrap();
    let options = AgentOptions {
        protector: Arc::new(FilePermissions),
        ipc: false,
        discovery_port: Some(port),
        ..AgentOptions::new(AppPaths::create(dir.path(), false).unwrap())
    };
    let agent = Agent::new(options).unwrap();
    agent.shared.settings.update(|s| s.tcp_port = super::comun::own_port().into()).unwrap();
    agent.start();
    let id = agent.shared.identity.device_id.clone();
    super::comun::until("se anuncia", || radar.hints.lock().unwrap().iter().any(|h| h.device_id == id)).await;
    agent.shutdown().await;
    super::comun::until("se despide", || radar.byes.lock().unwrap().contains(&id)).await;
}
