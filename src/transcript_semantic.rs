use reqwest::{blocking::Client, redirect::Policy};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::io::Read;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, RecvTimeoutError},
};
use std::time::Duration;

const PORT: u16 = 8080;
const MODEL: &str = "qwen4-35b-a3b-ukisai-gsq-rco-iq2_s";
const BATCH_SIZE: usize = 10;
const RESPONSE_LIMIT: u64 = 1_048_576;
const CANCELLED: &str = "已取消語意檢查。";
const PROMPT: &str = "你是華語語音辨識逐字稿校對員。每行是獨立的對話，格式為「前句｜待判句｜後句」，前後句可能空白。只判斷中間的待判句是否值得複聽，若有前後句可參考語境。2=明顯詞義矛盾、不通順、疑似同音錯字或亂碼；1=有具體可疑處但也可能合理；0=語意自然或只有標點、口語、簡繁問題，不能僅因存在同音詞就標記。不可改寫。依照輸入順序，每句只輸出一個等級數字，";

pub(super) fn check(
    lines: &[String],
    cancel: &AtomicBool,
    progress: impl Fn(&[u8]),
) -> Result<(), String> {
    #[cfg(test)]
    if crate::smoke_endpoint().is_some() {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        if !lines.is_empty() {
            progress(&vec![0; lines.len()]);
        }
        return Ok(());
    }
    check_at(PORT, lines, cancel, progress)
}

fn check_at(
    port: u16,
    lines: &[String],
    cancel: &AtomicBool,
    progress: impl Fn(&[u8]),
) -> Result<(), String> {
    if lines.is_empty() {
        return Ok(());
    }
    let endpoint = format!("http://127.0.0.1:{port}/v1/chat/completions");
    let model_endpoint = endpoint.clone();
    let models = wait_for_request(cancel, move || {
        subtitle_crew::film::available_models(&model_endpoint, None)
    })?;
    if !models.iter().any(|model| model == MODEL) {
        return Err(format!(
            "本機服務沒有語意檢查模型 {MODEL}，請先載入模型再試。"
        ));
    }

    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| "無法建立本機語意檢查連線。")?;
    for batch in lines.chunks(BATCH_SIZE) {
        let request = client.post(&endpoint).json(&request_body(batch));
        let count = batch.len();
        let scores = wait_for_request(cancel, move || {
            let response = request.send().map_err(|error| {
                if error.is_timeout() {
                    "本機語意檢查逾時，請重試。"
                } else {
                    "無法連上本機語意模型服務，請確認服務已啟動後再試。"
                }
            })?;
            let status = response.status();
            if !status.is_success() {
                return Err(format!(
                    "本機語意檢查請求失敗（HTTP {}）。",
                    status.as_u16()
                ));
            }
            let mut bytes = Vec::new();
            response
                .take(RESPONSE_LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| "無法讀取本機語意模型回應。")?;
            if bytes.len() as u64 > RESPONSE_LIMIT {
                return Err("本機語意模型回應過大。".into());
            }
            let response =
                serde_json::from_slice(&bytes).map_err(|_| "本機語意模型回應格式不符。")?;
            parse_scores(&response, count)
        })?;
        progress(&scores);
    }
    Ok(())
}

fn wait_for_request<T: Send + 'static>(
    cancel: &AtomicBool,
    request: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCELLED.into());
    }
    // shortcut: 已送出的本機請求會等到回覆或逾時，需要中止推論時改用可取消的 HTTP。
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .spawn(move || {
            let _ = sender.send(request());
        })
        .map_err(|_| "無法啟動本機語意檢查請求。")?;
    loop {
        let result = receiver.recv_timeout(Duration::from_millis(50));
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        match result {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("本機語意檢查意外中斷。".into()),
        }
    }
}

fn request_body(batch: &[String]) -> Value {
    let limit = if batch.len() == BATCH_SIZE {
        "十句"
    } else {
        "所有等級數字"
    };
    let mut prompt = format!("{PROMPT}{limit}以英文逗號隔開，不要其他文字。");
    for (index, text) in batch.iter().enumerate() {
        let text = text.replace(['\r', '\n'], " ");
        let _ = write!(prompt, "\n{}. ｜{text}｜", index + 1);
    }
    let grammar = if batch.len() == 1 {
        "root ::= [012]".to_owned()
    } else {
        format!("root ::= [012] (\",\" [012]){{{}}}", batch.len() - 1)
    };
    json!({
        "model": MODEL,
        "messages": [{"role": "user", "content": prompt}],
        "temperature": 0,
        "seed": 2026,
        "max_tokens": 35,
        "grammar": grammar,
    })
}

fn parse_scores(response: &Value, count: usize) -> Result<Vec<u8>, String> {
    if response["model"].as_str() != Some(MODEL) {
        return Err(format!("本機服務回應的模型不符，請確認已載入 {MODEL}。"));
    }
    let score_error = "本機語意模型回傳的分數格式或句數不符。";
    let [choice] = response["choices"]
        .as_array()
        .map(Vec::as_slice)
        .ok_or(score_error)?
    else {
        return Err(score_error.into());
    };
    let content = choice["message"]["content"].as_str().ok_or(score_error)?;
    let scores: Option<Vec<u8>> = content
        .trim()
        .split(',')
        .map(|value| match value.as_bytes() {
            [digit @ b'0'..=b'2'] => Some(digit - b'0'),
            _ => None,
        })
        .collect();
    scores
        .filter(|scores| scores.len() == count)
        .ok_or_else(|| score_error.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    fn listener() -> (u16, TcpListener) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        (listener.local_addr().unwrap().port(), listener)
    }

    fn read_request(listener: &TcpListener) -> (TcpStream, String, Value) {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut start = String::new();
        reader.read_line(&mut start).unwrap();
        let mut length = 0;
        loop {
            let mut header = String::new();
            assert_ne!(reader.read_line(&mut header).unwrap(), 0);
            if header == "\r\n" {
                break;
            }
            if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        (
            stream,
            start,
            serde_json::from_slice(&body).unwrap_or(Value::Null),
        )
    }

    fn reply(mut stream: TcpStream, status: &str, headers: &str, body: &Value) {
        let body = body.to_string();
        write!(stream, "HTTP/1.1 {status}\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    }

    fn models(listener: &TcpListener, name: &str) {
        let (stream, start, body) = read_request(listener);
        assert_eq!(start, "GET /v1/models HTTP/1.1\r\n");
        assert!(body.is_null());
        reply(stream, "200 OK", "", &json!({"data": [{"id": name}]}));
    }

    fn completion(name: &str, content: &str) -> Value {
        json!({"model": name, "choices": [{"message": {"content": content}}]})
    }

    #[test]
    fn batches_independent_lines_and_reports_validated_progress() {
        let (port, listener) = listener();
        let mock = thread::spawn(move || {
            models(&listener, MODEL);
            for (size, content) in [(10, "0,1,2,0,1,2,0,1,2,0"), (1, "2")] {
                let (stream, start, body) = read_request(&listener);
                assert_eq!(start, "POST /v1/chat/completions HTTP/1.1\r\n");
                assert_eq!(body["model"], MODEL);
                assert_eq!(body["temperature"], 0);
                assert_eq!(body["seed"], 2026);
                assert_eq!(body["max_tokens"], 35);
                assert_eq!(body["messages"].as_array().unwrap().len(), 1);
                assert_eq!(body["messages"][0]["role"], "user");
                let messages = body["messages"][0]["content"].as_str().unwrap();
                let entries: Vec<_> = messages.lines().skip(1).collect();
                let expected: Vec<_> = (1..=size)
                    .map(|index| format!("{index}. ｜測試 {index}｜"))
                    .collect();
                assert_eq!(entries, expected);
                let grammar = if size == 10 {
                    "root ::= [012] (\",\" [012]){9}"
                } else {
                    "root ::= [012]"
                };
                assert_eq!(body["grammar"], grammar);
                reply(stream, "200 OK", "", &completion(MODEL, content));
            }
        });
        let lines = (1..=11)
            .map(|index| format!("測試\n{}", (index - 1) % 10 + 1))
            .collect::<Vec<_>>();
        let progress = RefCell::new(Vec::new());
        check_at(port, &lines, &AtomicBool::new(false), |scores| {
            progress.borrow_mut().push(scores.to_vec());
        })
        .unwrap();
        assert_eq!(
            progress.into_inner(),
            [vec![0, 1, 2, 0, 1, 2, 0, 1, 2, 0], vec![2]]
        );
        mock.join().unwrap();
    }

    #[test]
    fn wrong_model_and_invalid_scores_are_rejected() {
        assert!(parse_scores(&completion("other", "0,1"), 2).is_err());
        assert!(parse_scores(&json!({"model": MODEL}), 2).is_err());
        for content in ["0", "0,1,2", "0,3", "0, 1", "0,01", "0,+1", "0，1", "0,1,"] {
            assert!(
                parse_scores(&completion(MODEL, content), 2).is_err(),
                "{content}"
            );
        }
    }

    #[test]
    fn invalid_batch_preserves_prior_progress() {
        let (port, listener) = listener();
        let mock = thread::spawn(move || {
            models(&listener, MODEL);
            for content in ["0,1,2,0,1,2,0,1,2,0", "1,2"] {
                let (stream, _, _) = read_request(&listener);
                reply(stream, "200 OK", "", &completion(MODEL, content));
            }
        });
        let progress = RefCell::new(Vec::new());
        let lines = vec!["測試".to_owned(); 11];
        assert!(check_at(port, &lines, &AtomicBool::new(false), |scores| {
            progress.borrow_mut().extend_from_slice(scores);
        })
        .unwrap_err()
        .contains("句數不符"));
        assert_eq!(progress.into_inner(), [0, 1, 2, 0, 1, 2, 0, 1, 2, 0]);
        mock.join().unwrap();
    }

    #[test]
    fn missing_model_stops_before_sending_lines() {
        let (port, listener) = listener();
        let mock = thread::spawn(move || {
            models(&listener, "other");
            listener.set_nonblocking(true).unwrap();
            listener
        });
        let error = check_at(port, &["測試".into()], &AtomicBool::new(false), |_| {
            panic!("意外回報進度");
        })
        .unwrap_err();
        assert!(error.contains(MODEL));
        assert_eq!(
            mock.join().unwrap().accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn launch_hint_and_redirect_rejection() {
        let (port, inactive) = listener();
        drop(inactive);
        let cancel = AtomicBool::new(false);
        let lines = ["測試".into()];
        assert!(check_at(port, &lines, &cancel, |_| {})
            .unwrap_err()
            .contains("請先啟動服務"));

        let (port, listener) = listener();
        let mock = thread::spawn(move || {
            models(&listener, MODEL);
            let (stream, _, _) = read_request(&listener);
            reply(
                stream,
                "307 Temporary Redirect",
                "Location: /elsewhere\r\n",
                &Value::Null,
            );
        });
        assert!(check_at(port, &lines, &cancel, |_| {})
            .unwrap_err()
            .contains("HTTP 307"));
        mock.join().unwrap();
    }

    #[test]
    fn cancels_while_waiting_without_reporting_progress() {
        let (port, listener) = listener();
        let (received, incoming) = mpsc::channel();
        let (release, hold) = mpsc::channel();
        let mock = thread::spawn(move || {
            models(&listener, MODEL);
            let (stream, _, _) = read_request(&listener);
            received.send(()).unwrap();
            hold.recv_timeout(Duration::from_secs(3)).unwrap();
            drop(stream);
        });
        let cancel = AtomicBool::new(false);
        thread::scope(|scope| {
            let (done, result) = mpsc::channel();
            let request_cancel = &cancel;
            scope.spawn(move || {
                done.send(check_at(port, &["測試".into()], request_cancel, |_| {
                    panic!("意外回報進度");
                }))
                .unwrap();
            });
            incoming.recv_timeout(Duration::from_secs(2)).unwrap();
            cancel.store(true, Ordering::Relaxed);
            assert_eq!(
                result
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap()
                    .unwrap_err(),
                CANCELLED
            );
            release.send(()).unwrap();
        });
        mock.join().unwrap();
    }
}
