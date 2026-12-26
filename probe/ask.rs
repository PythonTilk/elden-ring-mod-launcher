use std::process::Command;
fn main() {
    for exe in ["crash-abort.exe", "crash-null.exe"] {
        for q in [
            format!("*[System[Provider[@Name='Application Error'] and TimeCreated[timediff(@SystemTime) <= 60000]] and EventData[Data='{exe}']]"),
            format!("*[System[Provider[@Name='Application Error'] and TimeCreated[timediff(@SystemTime) <= 60000]]] and *[EventData[Data='{exe}']]"),
            "*[System[Provider[@Name='Application Error']]]".to_owned(),
        ] {
            let o = Command::new("wevtutil").args(["qe", "Application", "/c:1", "/rd:true", "/f:xml"]).arg(format!("/q:{q}")).output().unwrap();
            println!("--- {q}\n{:?}\nOUT {}\nERR {}", o.status, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        }
    }
}
