//! Una carpeta enorme. Va aparte de las demás pruebas: en un disco lento, guardar tantos archivos las dejaría sin tiempo.

use altoque_core::transfer::TransferState;

#[allow(dead_code)]
#[path = "it/comun.rs"]
mod comun;

use comun::*;

/// Con más de unos quince mil, la respuesta con sus permisos no cabía en una trama.
#[tokio::test(flavor = "multi_thread")]
async fn una_carpeta_con_miles_de_archivos_llega_entera() {
    const FILES: usize = 16_500;
    let (laura, andres) = (TestAgent::new("Laura"), TestAgent::new("Andrés"));
    pair(&laura, &andres).await;
    let folder = laura.source().join("Proyecto");
    for i in 0..FILES {
        if i % 1000 == 0 {
            std::fs::create_dir_all(folder.join(format!("{}", i / 1000))).unwrap();
        }
        std::fs::write(folder.join(format!("{}/{i}.txt", i / 1000)), []).unwrap();
    }
    let info = laura.agent.begin_send(trusted(&andres), vec![folder], None);
    until("sale la oferta", || info.is_finished() || info.state() == TransferState::Transferring).await;
    finished(&info).await;
    assert_eq!(info.state(), TransferState::Completed, "{:?}", info.details().error);
    assert_eq!(info.files_done() as usize, FILES);
    let arrived: usize = (0..=FILES / 1000).map(|i| names_in(&andres.inbox().join(format!("Proyecto/{i}"))).len()).sum();
    assert_eq!(arrived, FILES);
}
