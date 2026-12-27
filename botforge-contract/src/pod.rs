//! A job's pod. It has one form, with /dev/kvm. Nothing that a client sent is in it but the numbers by which the scheduler places it, so
//! that an admission policy can refuse any other.

use crate::{protocol::Kind, JobId};
use serde_json::{json, Value};

/// The jobs' namespace. The API is in one of its own, `builder`.
pub const NAMESPACE: &str = "builds";

/// What the cluster's own objects are called, for the pods to fit them. The defaults are for a cluster
/// that is made for this.
#[derive(serde::Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields, default)]
pub struct Names {
    /// The prefix of the labels and the annotation on a Job: PREFIX/owner, /kind and /record.
    pub labels: String,
    /// The label that a build node has. Its value is `builds`.
    pub role: String,
    /// The key of the taint that keeps all others off it.
    pub taint: String,
    /// `Never` where the images are loaded on the nodes by hand.
    pub pull: Pull,
}

#[derive(serde::Deserialize, serde::Serialize, Debug, Clone, Copy)]
pub enum Pull {
    Always,
    IfNotPresent,
    Never,
}

impl Default for Names {
    fn default() -> Names {
        Names {
            labels: "botforge.builds".into(),
            // A kubelet can't give its own node a label with this prefix.
            role: "node-restriction.kubernetes.io/botforge-role".into(),
            taint: "botforge/builds".into(),
            pull: Pull::IfNotPresent,
        }
    }
}

impl Names {
    pub fn owner(&self) -> String {
        format!("{}/owner", self.labels)
    }

    pub fn job_kind(&self) -> String {
        format!("{}/kind", self.labels)
    }

    /// An annotation: the Record.
    pub fn record(&self) -> String {
        format!("{}/record", self.labels)
    }
}

/// The one place that a job writes: an empty directory as big as the disk that it asked for.
pub const WORK: &str = "/work";
/// What the API puts in. It is there as a whole when the job starts: `put` has it from a parcel with
/// `job.json`, `tree.tar` and `uses/...`.
pub const JOB: &str = "/work/in/job.json";
/// The commit's files, without .git.
pub const TREE: &str = "/work/in/tree";
/// What it uses, by the paths that it finds under the tree's `build/artifact`.
pub const USES: &str = "/work/in/uses";
/// Where botforge keeps its downloads, which it checks by their sums.
pub const ASSETS: &str = "/work/in/assets";
/// What the API takes out: the log, all that was made, and `end.json`, written last.
pub const LOG: &str = "/work/out/log";
pub const MADE: &str = "/work/out/made";
pub const END: &str = "/work/out/end.json";

/// The program of each of the images: the pod starts it without an argument, and the API calls
/// it by exec with one of the verbs.
pub const PROGRAM: &str = "/usr/local/bin/botforge-job";
/// Its stdin is a parcel; when its end has come, the job starts, and `put` ends with 0. For one that
/// was cut off nothing starts, and it can be sent again. For a job that has started it ends with
/// HAS, and changes nothing.
pub const PUT: &str = "put";
pub const HAS: i32 = 3;
/// `log FROM LINES [SEARCH]`: the door's answer to a log's call, as its JSON. FROM 0: the last ones.
pub const LOG_OF: &str = "log";
/// Ends when the job has, with `end.json` on stdout.
pub const WAIT: &str = "wait";
/// A parcel on stdout: `log`, and all of `out/made` as `made/...`. It can be asked again.
pub const TAKE: &str = "take";
/// The API has it all: the pod may end.
pub const LEAVE: &str = "leave";

/// How long a pod may be there beside the job's own time: for its files to go in and out.
pub const SPARE_SECS: u64 = 3600;
/// The most of a job's output that its log keeps: the job runs on, and the log says that there was more.
pub const LOG_MOST: u64 = 1 << 30;
/// What a pod has over the job's disk: for the log, twice, and for the time until the program sees
/// that a job is over its disk.
pub const BESIDE: u64 = 2 << 30;
/// An ended Job goes by itself after so long, if the API hasn't removed it.
pub const TTL_SECS: u64 = 24 * 3600;

/// What a job asks for.
#[derive(Debug, Clone, Copy)]
pub struct Size {
    pub cpu_milli: u64,
    pub memory: u64,
    pub disk: u64,
    pub timeout_secs: u64,
}

pub fn name(id: JobId) -> String {
    format!("job-{id}")
}

/// What the configuration tells a job, by the names below in its environment: a proxy near its node, and
/// where a repository has its pin.
#[derive(Default, Clone, Copy)]
pub struct Given<'a> {
    /// A proxy for Debian's packages, a URL. The repository's own scripts read it.
    pub apt: Option<&'a str>,
    /// The file in a repository that pins botforge.
    pub pin: Option<&'a str>,
}

pub const APT: &str = "APT_PROXY";
pub const PIN: &str = "BOTFORGE_JOB_PIN";

/// The Job, whose record the API adds as an annotation. `image` is NAME@sha256:DIGEST.
pub fn job(
    id: JobId,
    kind: Kind,
    owner: &str,
    size: Size,
    image: &str,
    given: Given,
    names: &Names,
) -> Value {
    let disk = (size.disk + BESIDE).to_string();
    let labels = json!({names.owner(): owner, names.job_kind(): kind.as_str()});
    let resources = json!({
        "cpu": format!("{}m", size.cpu_milli),
        "memory": size.memory.to_string(),
        "ephemeral-storage": disk,
    });
    let mut pod = json!({
        "restartPolicy": "Never",
        // The usual runtime, with /dev/kvm in the container.
        "runtimeClassName": "kvm",
        // The pod's and not the Job's: that one also counts the time in which nothing has room.
        "activeDeadlineSeconds": size.timeout_secs + SPARE_SECS,
        "hostUsers": false,
        "nodeSelector": {&names.role: "builds"},
        "tolerations": [{"key": names.taint, "operator": "Exists", "effect": "NoSchedule"}],
        "automountServiceAccountToken": false,
        "enableServiceLinks": false,
        "dnsPolicy": "Default",
        "securityContext": {
            "runAsNonRoot": true, "runAsUser": 1000, "runAsGroup": 1000, "fsGroup": 1000,
            "seccompProfile": {"type": "RuntimeDefault"},
        },
        "containers": [{
            "name": "job",
            "image": image,
            "imagePullPolicy": names.pull,
            "command": [PROGRAM],
            "securityContext": {
                "allowPrivilegeEscalation": false,
                "capabilities": {"drop": ["ALL"]},
                "readOnlyRootFilesystem": true,
            },
            "resources": {"requests": resources, "limits": resources},
            "volumeMounts": [
                {"name": "work", "mountPath": WORK},
                {"name": "work", "mountPath": "/tmp", "subPath": "tmp"},
            ],
        }],
        "volumes": [{"name": "work", "emptyDir": {"sizeLimit": disk}}],
    });
    let env: Vec<Value> = [(APT, given.apt), (PIN, given.pin)]
        .iter()
        .filter_map(|(name, value)| Some(json!({"name": name, "value": (*value)?})))
        .collect();
    if !env.is_empty() {
        pod["containers"][0]["env"] = env.into();
    }
    json!({
        "apiVersion": "batch/v1",
        "kind": "Job",
        "metadata": {"name": name(id), "namespace": NAMESPACE, "labels": labels},
        "spec": {
            "backoffLimit": 0,
            "ttlSecondsAfterFinished": TTL_SECS,
            "template": {"metadata": {"labels": labels}, "spec": pod},
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(kind: Kind, given: Given, names: &Names) -> Value {
        let size = Size {
            cpu_milli: 4000,
            memory: 8 << 30,
            disk: 10 << 30,
            timeout_secs: 900,
        };
        job(12, kind, "alice", size, "b@sha256:2", given, names)
    }

    #[test]
    fn one_form_and_no_other() {
        let given = Given {
            apt: Some("http://apt:1"),
            pin: Some("a/pin"),
        };
        let names: Names =
            serde_json::from_str(r#"{"role": "a/role", "pull": "Never"}"#).expect("names");
        for kind in [Kind::Build, Kind::Test] {
            let job = of(kind, given, &names);
            let pod = &job["spec"]["template"]["spec"];
            assert_eq!(pod["containers"][0]["image"], "b@sha256:2");
            assert_eq!(pod["runtimeClassName"], "kvm");
            assert_eq!(pod["activeDeadlineSeconds"], 900 + SPARE_SECS);
            assert_eq!(pod["nodeSelector"], json!({"a/role": "builds"}));
            assert_eq!(pod["tolerations"][0]["key"], "botforge/builds");
            assert_eq!(pod["containers"][0]["imagePullPolicy"], "Never");
            // Nothing of another job is there: it has no volume but its own empty one.
            let own = json!([{"name": "work", "emptyDir": {"sizeLimit": "12884901888"}}]);
            assert_eq!(pod["volumes"], own);
            let mounts = pod["containers"][0]["volumeMounts"].as_array();
            let mounts = mounts.expect("mounts").iter();
            assert!(mounts.clone().count() == 2 && mounts.clone().all(|m| m["name"] == "work"));
            assert!(pod["initContainers"].is_null());
            // Of the environment what the configuration has, and nothing more.
            let env = json!([
                {"name": "APT_PROXY", "value": "http://apt:1"},
                {"name": "BOTFORGE_JOB_PIN", "value": "a/pin"},
            ]);
            assert_eq!(pod["containers"][0]["env"], env);
        }
        let without = of(Kind::Build, Given::default(), &Names::default());
        let pod = &without["spec"]["template"]["spec"];
        assert_eq!(pod["containers"][0]["env"], Value::Null);
    }

    #[test]
    fn a_pod_has_no_rights() {
        let job = of(Kind::Test, Given::default(), &Names::default());
        let pod = &job["spec"]["template"]["spec"];
        assert_eq!(pod["hostUsers"], false);
        assert_eq!(pod["automountServiceAccountToken"], false);
        assert_eq!(pod["enableServiceLinks"], false);
        let its = json!({
            "runAsNonRoot": true, "runAsUser": 1000, "runAsGroup": 1000, "fsGroup": 1000,
            "seccompProfile": {"type": "RuntimeDefault"},
        });
        assert_eq!(pod["securityContext"], its);
        let own = json!({
            "allowPrivilegeEscalation": false,
            "capabilities": {"drop": ["ALL"]},
            "readOnlyRootFilesystem": true,
        });
        assert_eq!(pod["containers"][0]["securityContext"], own);
    }
}
