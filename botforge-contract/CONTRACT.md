# What the parts of the builder agree on

`botforge-contract` is a library that the builder's API, its job program and its client share, not a program: the names,
the types and the pod's form that all three have to agree on. This page says them in words, and the code wins over it.

**The builder runs `botforge build` and `botforge test` on a Kubernetes cluster,** so that whoever asks for them needs no
`/dev/kvm` of their own. A client pushes a commit and asks for a target of it. The builder runs that as a job in a pod
of its own, and gives back its log, how it ended and the files that it made. It takes no other kind of job.

```
client -> API -> a job's pod, with botforge and the job program, `botforge-job`, in it
           \-> an S3 store, which has what is left of each job
```

**The API isn't in this repository yet.** What this page says of it is what the job program counts on.

## What a client may ask: `door.rs`

A client pushes with git, or sends one request: a line of JSON, answered by a line of JSON.

- **Each request has its version,** and the API takes its own and the one before. So the API is updated first, and a
  client may be a release behind. What is new in a request has a default; what is new in an answer, a client passes
  over. A new kind, state or answer goes only to who asked in the version that has it.
- **Who calls isn't said in a request.** The API knows it by the way that the connection came.
- **A client sees its own jobs alone.** Of another's it is shown the name and the issue in `list`, and for the rest it
  is told that there is no such job.

## A job, from its commit to its files

1. **The client pushes** the commit into a repository that it has to itself, and asks for the job with `queue`. One
   larger than the API's `validate::Policy` allows is refused.
2. **The API makes a Kubernetes Job** by `pod::job`. Until a node has room for it, it waits as a pending pod.
3. **The API gives the pod its files,** by `botforge-job put`: what the job is (`Work`), the commit's files, and what
   earlier jobs made that this one uses. They go as one parcel (`parcel.rs`), and one that is cut off starts nothing.
4. **`botforge-job` runs botforge** at the commit's top, with the memory that the pod has beside qemu's. The commit's own
   `.botforge.prepare KIND TARGET` runs first, if there is one. What earlier jobs made is in `build/artifact`, and
   what is new or changed there at the end is what this job made.
5. **`botforge-job` ends it,** also when its time is over or it has written more than it asked for. Then it ends every
   other process in the pod, and writes how the job ended (`End`).
6. **The API waits** by `botforge-job wait`, has the log and the files by `take`, writes them to the store, and removes
   the pod after `leave`. While a job runs, its log comes from `botforge-job log`.

**A job's code is a stranger's, and so is all that comes out of its pod:**

- **How a job ended is the program's word, not the job's.** The program takes away whatever the job put in the place of
  that answer, and changes its own name to `job-ended`, which no other process can do for it. It is root's in the image,
  with mode 0711, so the job can't look into what the API starts there.
- The API checks each file's name by `store::is_path`, and counts the bytes as they come, up to the job's disk.

## The pod: `pod.rs`

- One container, with `/dev/kvm` by the runtime class `kvm`. It runs as uid 1000 in a user namespace of its own, with no
  capabilities, no service account's token and a root that is read-only.
- **`/work` is the one place to write**, with `/tmp` in it. It has `BESIDE` more than the job asked for, so that one that
  is over its disk can be ended and its log kept. What the job has there is counted every second or so, so it can be
  over for a moment. The log keeps the first `LOG_MOST`.
- **One image,** named by its digest, with botforge, `tar` and `/usr/local/bin/botforge-job`. It says which botforge it
  has in `/usr/local/share/botforge-job/botforge.Dockerfile`.
- **Its environment has what the operator gives, and nothing else:** `APT_PROXY`, for the repositories' own scripts, and
  `BOTFORGE_JOB_PIN`, the file in which a repository pins its botforge image. With that, a commit that pins another is
  refused.
- What the cluster calls its labels, its taint and its `imagePullPolicy` is configuration: `Names`.

## The store: `store.rs`

| Name in the bucket `botforge-results` | What |
|---|---|
| `jobs/ID/tree/OWNER/REQUEST/COMMIT.tar` | the commit's files, from the queueing until the job has them |
| `jobs/ID/log`, `jobs/ID/made/PATH` | the log, and each file that the job made |
| `jobs/ID/record.json` | `Record`, written last |

The bucket's own rule removes them some days after they were written, whether the API is there or not.
