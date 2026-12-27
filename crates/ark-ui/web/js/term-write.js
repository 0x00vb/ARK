// Keys typed into a terminal, sent in order and once. A runtime that orders writes says so in
// its answer; from then on later keys do not wait for earlier ones to be answered, so a
// terminal on a far computer takes them one round trip after they are typed, not one each.

// The most writes on their way. A browser holds only a few connections to one address.
const IN_FLIGHT = 8;
/// A write with no answer by then failed: the keys after it are not kept to land much later.
const LATE = 20000;

const inTime = (sent) => {
  let timer;
  const late = new Promise((_, no) => { timer = setTimeout(() => no(new Error("The Terminal is not answering")), LATE); });
  return Promise.race([sent, late]).finally(() => clearTimeout(timer));
};

/// `send({data, sequence, stream})` makes one write; `failed(error)` hears the first that did
/// not work. What was still waiting is dropped then, never sent again.
export function terminalKeys(send, failed) {
  let pending = "";
  let flying = 0;
  let run = null;
  const fresh = () => ({ stream: Math.random().toString(36).slice(2), sequence: 1, ordered: false });
  const pump = () => {
    while (pending && flying < (run.ordered ? IN_FLIGHT : 1)) {
      const data = pending;
      const mine = run;
      pending = "";
      flying += 1;
      inTime(send({ data, sequence: mine.sequence++, stream: mine.stream })).then(
        (answer) => { mine.ordered = answer?.ordered === true; },
        (error) => {
          if (mine !== run) return;
          run = fresh();
          pending = "";
          failed(error);
        },
      ).finally(() => {
        flying -= 1;
        pump();
      });
    }
  };
  run = fresh();
  return {
    write(data) {
      pending += data;
      pump();
    },
    /// A new terminal: numbers start over.
    restart() {
      pending = "";
      run = fresh();
    },
  };
}
