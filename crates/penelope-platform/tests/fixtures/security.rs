#![forbid(unsafe_code)]
use std::{
    env, fs,
    io::{self, Write},
    process::exit,
};

fn main() -> io::Result<()> {
    let mut args: Vec<_> = env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "connect") {
        std::os::unix::net::UnixStream::connect(&args[1]).unwrap();
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "dns") {
        use std::net::ToSocketAddrs;
        assert!(("localhost", 80).to_socket_addrs()?.next().is_some());
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "-i") {
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        args = input.split_whitespace().map(str::to_owned).collect();
    }
    let flag = |name: &str| {
        args.windows(2)
            .find(|p| p[0] == name)
            .map(|p| p[1].as_str())
            .unwrap()
    };
    let path = env::current_exe()?
        .parent()
        .unwrap()
        .join("items")
        .join(flag("-s").replace('/', "_"));
    match args[0].as_str() {
        "add-generic-password" => {
            let data = flag("-X");
            let bytes: Vec<_> = (0..data.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&data[i..i + 2], 16).unwrap())
                .collect();
            fs::write(path, bytes)
        }
        "find-generic-password" => {
            let Ok(raw) = fs::read(path) else {
                eprintln!("could not be found");
                exit(44)
            };
            if std::str::from_utf8(&raw)
                .is_ok_and(|s| s.chars().all(|c| c >= ' ' || matches!(c, '\n' | '\t')))
            {
                io::stdout().write_all(&raw)
            } else {
                for b in raw {
                    print!("{b:02x}")
                }
                Ok(())
            }
        }
        "delete-generic-password" => {
            if fs::remove_file(path).is_err() {
                exit(44)
            }
            Ok(())
        }
        _ => exit(1),
    }
}
