//! SFilE core command line prororype
//! 
//! sfile (core_operation sub_operation)) (<core_expr>) (<sub_expr>) command format
//! 
//! sfile | core_operation | sub_operation | <core_expr>       | <sub_expr>    |
//! sfile | s              | null          | <root_dir>        | null          | example 1
//! sfile | s              | q             | <root_dir>        | <SetA U SetB> | example 2
//! sfile | f              | null          | <cached_set_tree> | null          | example 3
//! 
//! example 1: sfile s /root/bin scans the directory returns the full set tree with count of members in each set
//! example 2: sfile sq /root/bin '.jpg U name:b*' scans directory returns all filse in set has .jpg extention or starts with letter "b"
//! example 3: sfile f  '(.img | .pdf) & y:2007 & l* & *fig*' fuzzy find in latest set cache for a file that has and extention .img or .pdf in the year 2007 and starts with the letter l and has the charecters "fig" in the name
//! 
use std::env;

fn main() {
    let args: Vec<String> = env::args().collect();
    let args = clean_c_args(args).expect("Argument validation failed");
    
    let query = &args[1];
    let file_path = &args[2];

    println!("args1 = {query} | args2 = {file_path}")
}

fn clean_c_args(mut args: Vec<String>) -> Result<Vec<String>, String> {
    
    // Debugging
    #[cfg(debug_assertions)]
    println!("Arguments: {:?}", args);



    // Validation and cleaning

    Ok(args)
}

fn dispatch(command:Command){
    match command {

        Command::S { path } => set_tree::run(path)
        

    }
}