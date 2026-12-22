# Evidence-Based Design of a Software Spaced-Repetition Engine

## Executive synthesis

The strongest conclusion from the learning-science literature is not that one particular scheduler has been proven universally optimal. It is that **a good spaced-repetition system should combine repeated effortful retrieval, spacing across sessions, corrective feedback after failures, and adaptive scheduling that accounts for both the learner and the item**. The causal evidence for those ingredients is substantially stronger than the evidence for any particular production algorithm such as SM-2, FSRS, half-life regression, or MEMORIZE. Meta-analyses and classroom studies consistently support distributed practice and retrieval practice, including over educationally meaningful delays. citeturn421940search0turn421940search2turn775014search0turn775014search6

For a new general-purpose software engine, my recommended default is therefore **not “implement SM-2” and not quite “copy FSRS.”** It is a modular, probabilistic **memory-state architecture in the FSRS/DSR family**, with a learned estimate of item stability, difficulty, and current retrievability; population priors for cold start; learner-specific parameter fitting as data accumulate; and scheduling by a configurable target probability of recall. The scheduling objective should explicitly trade retention against review cost rather than mechanically multiplying previous intervals. This recommendation is supported by several strands of evidence: adaptive personalized schedules have beaten matched fixed schedules in prospective experiments; psychologically informed models such as Pavlik–Anderson have produced causal gains; personalized review produced better end-of-course retention in a semester-long study; and modern probabilistic schedulers substantially outperform older heuristics on retrospective recall-prediction benchmarks. citeturn292815search1turn292815search2turn475879search0turn345938search2

The important caveat is that **predicting recall better is not the same as experimentally demonstrating better learning**. FSRS has particularly strong open retrospective prediction results relative to SM-2 and HLR on Anki review histories, but those benchmarks optimize prediction of future review outcomes rather than randomly assigning learners to schedulers and measuring delayed retention at equal study time. The MaiMemo algorithms underlying the intellectual lineage of FSRS have peer-reviewed modeling and optimization evidence, while the exact current FSRS implementation remains much more strongly validated as a predictive model than as a prospectively randomized educational intervention. citeturn345938search2turn331811search0turn331811search2turn898743search4

The architecture should also treat spaced repetition as **one component of learning**, not as a general theory of instruction. It is especially well supported for maintaining retrievable declarative knowledge. Retrieval practice can also improve conceptual application and transfer, and adaptive sequencing has shown benefits for perceptual-category learning, but flashcard-like recall probabilities do not fully represent conceptual understanding, procedural skill, discrimination, transfer, or interference between related concepts. Those domains require richer task design and, ideally, additional latent state beyond “will this item be recalled?” citeturn775014search4turn475879search5turn295683search3

## What the cognitive science actually establishes

### Spacing is real, but there is no universal optimal interval

The spacing effect is among the most replicated findings in memory research. Cepeda and colleagues’ 2006 quantitative review covered 839 assessments from 317 experiments and found that spaced learning generally produces better delayed retention than massed repetition. Crucially for software scheduling, the best spacing interval was not constant: the optimal interstudy interval increased as the intended retention interval increased. DOI: **10.1037/0033-2909.132.3.354**, published May 2006. citeturn421940search0

A large follow-up experiment involving more than 1,350 participants tested gaps up to roughly 3.5 months and final retention intervals up to one year. The relationship was an inverted-U: making the gap longer initially improved later retention, but excessively long gaps eventually hurt it. For short final-test delays, the optimal gap represented a comparatively large fraction of the desired retention horizon; for a one-year horizon, the best gap was proportionally smaller. DOI: **10.1111/j.1467-9280.2008.02209.x**, published November 2008. citeturn421940search1

This matters architecturally because “double the interval every time” is not a law of memory. The correct scheduling interval depends on current memory strength, prior repetitions, material, learner, and the time horizon over which retention matters. A 2021 meta-analysis specifically examining **spaced retrieval practice** found a large advantage over massed retrieval, \(g=0.74\), but found essentially no overall advantage of expanding intervals over uniform spacing, \(g=0.034\). DOI: **10.1007/s10648-020-09572-8**, published 2021. citeturn775014search1turn775014search9

More recent applied evidence points in the same general direction. A meta-analysis of classroom distributed practice reported a moderate advantage for distributed over massed practice, \(d=0.54\), while noting heterogeneity and a limited number of ecologically realistic studies. citeturn775014search6

The engineering implication is that **spacing should be adaptive and horizon-sensitive**, not a fixed geometric sequence.

### Retrieval is not merely measurement; it is part of learning

Repeated retrieval itself causally strengthens later retention. In Karpicke and Roediger’s influential 2008 experiment, repeated testing after initial learning substantially improved delayed memory, whereas continued restudy after successful retrieval did not provide the same benefit. DOI: **10.1126/science.1152408**, published February 15, 2008. citeturn421940search3

Rowland’s 2014 meta-analysis of the testing effect concluded that retrieval practice reliably improves later retention relative to restudy, with larger benefits when initial tests require more effortful recall rather than mere recognition. DOI: **10.1037/a0037559**, published November 2014. citeturn421940search2turn421940search7

A systematic review of authentic school and classroom research screened nearly 2,000 abstracts and coded 50 experiments involving 5,374 learners. Retrieval practice benefited learning across educational levels, content areas, retention intervals, and test formats; most of the evidence nevertheless came from WEIRD populations, limiting cultural generalizability. Published in *Educational Psychology Review* in 2021. citeturn775014search0

This argues strongly against a spaced-repetition engine whose “review” can be satisfied merely by re-presenting information. The default interaction should require **attempted retrieval before answer exposure**.

### Corrective feedback is especially valuable after failure

Retrieval without feedback can improve memory, but feedback materially improves learning when the learner fails. In a 2005 experiment on foreign-language vocabulary, supplying the correct answer after incorrect retrieval produced very large improvements in one-week retention; feedback after already-correct responses added comparatively little. DOI: **10.1037/0278-7393.31.1.3**, published January 2005. citeturn295683search6

Reviews of retrieval practice likewise conclude that corrective feedback increases the benefits of testing, particularly where retrieval attempts are unsuccessful or errors might otherwise persist. citeturn295683search5turn475879search9

A good review loop is therefore:

**cue → genuine retrieval attempt → observable response → correctness judgment → corrective explanation when needed → memory-state update**.

The scheduler should not treat a failed review merely as a signal to shorten the next interval; the failed trial should also become an effective relearning event.

### Successive relearning is a stronger design principle than “review once when due”

Rawson and Dunlosky’s work on **successive relearning** is particularly relevant to system design. Their 2011 experiments found that practicing concepts to criterion initially and then relearning them across later sessions produced strong long-term retention, with later relearning sessions providing substantial benefits at relatively low additional practice cost. Their empirical recommendation in that paradigm was three successful recalls initially followed by relearning on three later occasions. DOI: **10.1037/a0023956**, published August 2011. citeturn295683search2

Subsequent experiments found very large advantages of successive relearning over single-session learning, while also showing a “relearning override”: once material had been successfully relearned across sessions, differences caused by the exact initial spacing schedule became much smaller. DOI: **10.1037/xap0000146**, published March 2018. citeturn295683search1

This has an important product implication: **the system should optimize a sequence of relearning opportunities, not obsess over finding one theoretically perfect next interval**. Robust repeated retrieval over multiple sessions can compensate for modest imperfections in any individual scheduling decision. citeturn295683search0turn295683search1

### “Desirable difficulty” should mean productive challenge, not maximal difficulty

The desirable-difficulties literature suggests that retrieval becomes educationally valuable when it is effortful enough to strengthen memory but not so difficult that the learner repeatedly fails. Spacing, retrieval practice, varying context, and sometimes interleaving can impose such useful difficulty. citeturn295683search7turn295683search8

This does **not** imply that the engine should deliberately drive recall probability as low as possible. The applied scheduling literature instead points toward keeping retrieval in a productive region where successful recall remains reasonably likely while still requiring effort. Mettler, Massey, and Kellman’s adaptive work explicitly uses ongoing performance to stretch spacing while maintaining successful responding, and adaptive schedules outperformed carefully matched fixed schedules in delayed learning measures. DOI: **10.1037/xge0000170**, published July 2016. citeturn475879search0turn475879search1

### Interleaving is useful, but it solves a somewhat different problem

Interleaving is often mentioned together with spacing, but its strongest rationale concerns **discrimination between competing categories or solution types**, not merely preventing forgetting. A 2019 meta-analysis of 59 studies found a moderate overall interleaving advantage, \(g=0.42\), but effects depended strongly on material. Interleaving was especially useful for category-like visual materials and produced smaller benefits for mathematics, while blocked practice was actually superior for some word-learning tasks. DOI: **10.1037/bul0000209**, published November 2019. citeturn295683search3

Accordingly, interleaving should be implemented as an **orthogonal sequencing policy** rather than baked into the forgetting model. A memory model answers “when does item \(i\) need another retrieval?” An interleaving policy answers “which neighboring or confusable material should surround that retrieval to improve discrimination?”

## Comparing the major scheduler families

| Approach | Core idea | What the evidence actually supports | Main weakness |
|---|---|---|---|
| **Leitner** | Move cards among boxes with progressively longer review intervals. | Captures the broad intuition of successful recall → longer spacing and failure → shorter spacing; consistent with the spacing principle, but the classic box rules themselves are not supported as an empirically optimal scheduler. | Coarse state representation, weak personalization, arbitrary interval policy. |
| **SM-2 / classic SuperMemo heuristics** | Maintain an “easiness factor”; multiply intervals after successful reviews and reset or reduce intervals after failure. | Historically important and practically effective relative to unscheduled study; its principles align with spacing and retrieval research. | Hand-designed heuristics; no explicit calibrated probability of recall or explicit optimization objective. Modern retrospective benchmarks show substantially poorer recall prediction than FSRS-family models. citeturn345938search2turn898743search3 |
| **Pavlik–Anderson / ACT-R-style models** | Estimate memory strength from recency, frequency, spacing and practice history, then choose reviews that maximize learning efficiency. | Strong because the algorithm was prospectively tested: the model-optimized condition produced significantly better recall and recall latency than comparison schedules. DOI: **10.1037/1076-898X.14.2.101**, June 2008. citeturn292815search2 | More complex, model assumptions may be domain-specific, parameter fitting is less straightforward for product teams. |
| **Personalized statistical memory models** | Fit individual/item forgetting dynamics and schedule the material predicted to benefit most from review. | Lindsey et al. found personalized review produced 16.5% better course retention than massed review and 10% better than a time-matched one-size-fits-all spaced schedule in a semester-long middle-school language course. DOI: **10.1177/0956797613504302**, March 2014. citeturn292815search1 | More data and infrastructure required; exact model may not transfer unchanged to every domain. |
| **Half-Life Regression (HLR)** | Predict a memory half-life from learner/item features, often using an exponential-style recall function. | Settles & Meeder reported substantially better retrospective recall prediction than several baselines and an operational engagement improvement in Duolingo. ACL 2016, DOI: **10.18653/v1/P16-1174**. citeturn292815search0turn292815search6 | Engagement is not retention; simple half-life/exponential assumptions are approximations; modern Anki benchmarks show HLR underperforming FSRS on that dataset. citeturn345938search2 |
| **MEMORIZE / optimal-control approaches** | Model forgetting probabilistically and solve for a review policy that balances recall against review cost. | Tabibian et al. derive optimal review intensities under specified memory models and report favorable results in a large natural experiment using Duolingo data. PNAS 2019, DOI: **10.1073/pnas.1815156116**. citeturn292815search3turn292815search4 | “Optimal” means optimal under the assumed model and utility function; their natural experiment is weaker causal evidence than a clean randomized trial. |
| **MaiMemo stochastic-shortest-path / dynamic memory models** | Alternate memory prediction with an explicit optimization problem over review cost. | Peer-reviewed KDD and IEEE work uses very large-scale learner logs and reports better prediction/scheduling cost than tested baselines. DOI: **10.1145/3534678.3539081** (2022); **10.1109/TKDE.2023.3251721** (2023). citeturn331811search0turn331811search2 | Much of the optimization evidence combines observational data, simulation, or deployment rather than clean independent RCTs. |
| **FSRS / DSR-family models** | Represent memory using difficulty \(D\), stability \(S\), and retrievability \(R\); fit parameters to review history and schedule when predicted \(R\) reaches a target. | Extremely strong open retrospective prediction results on Anki histories; interpretable latent memory state; individualized fitting; robust treatment of irregular review histories. citeturn898743search3turn898743search4 | Current superiority evidence is primarily **prediction evidence**, not randomized evidence of superior end-of-course learning or lower review burden at controlled retention. |
| **ARTS / response-time adaptive scheduling** | Infer learning strength from accuracy plus response latency and adapt spacing continuously. | Prospective experiments show adaptive sequencing can outperform fixed schedules, with durable delayed benefits; effects have also extended to perceptual categorization and transfer. citeturn475879search0turn475879search5 | Response latency is noisy, device/context dependent, and may reflect motor or interface factors rather than memory alone. |

The ranking therefore depends on what is being ranked. **For causal evidence that adaptivity itself can improve learning**, Pavlik–Anderson, Lindsey et al., and ARTS are particularly persuasive because they include prospective experimental comparisons. citeturn292815search1turn292815search2turn475879search0 **For transparent modern recall modeling at product scale**, FSRS/DSR is currently especially attractive. Its public benchmark uses temporally separated training/test histories and evaluates metrics such as log loss and calibration-oriented RMSE; in those retrospective data, FSRS versions substantially outperform SM-2, HLR, and several other models. The benchmark is open-source rather than an independent peer-reviewed randomized trial, so it should be interpreted as strong engineering evidence about prediction, not definitive educational-outcome evidence. citeturn345938search2turn898743search4

A useful lesson from this literature is that **model quality and scheduling policy should be separated**. A system may have an excellent probability-of-recall predictor but a poor utility function for deciding what to review; conversely, an elegant optimization policy cannot compensate for badly calibrated memory estimates. Tabibian et al. explicitly make this distinction by treating memory modeling and optimal control as separable components, while the MaiMemo work similarly alternates state prediction and schedule optimization. citeturn292815search4turn331811search2

## The recommended architecture

The most defensible architecture is a **modular probabilistic memory engine with a target-retention scheduler**, surrounded by separate modules for pedagogy, sequencing, and evaluation.

At the item–learner level, maintain a state such as

\[
x_{u,i,t} =
\{S,\;D,\;R,\;n_\text{success},\;n_\text{failure},\;\Delta t,\;
\text{latency},\;\text{confidence},\;\text{content features},\;\sigma\}
\]

where \(S\) is a measure of memory stability, \(D\) represents item/learner difficulty, \(R\) is the current probability of successful retrieval, and \(\sigma\) captures model uncertainty. FSRS explicitly uses the first three concepts—difficulty, stability and retrievability—and estimates model parameters from review histories. citeturn898743search3turn345938search7

Conceptually, retrievability is a decay function,

\[
R(t) = f(\Delta t,S,\theta),
\]

with \(R\) falling as time since successful retrieval increases and falling more slowly as memory stability grows. One simple model is exponential,

\[
R(t)=2^{-\Delta t/h},
\]

where \(h\) is a learned half-life, as in HLR. Modern DSR/FSRS approaches use more flexible forgetting functions. There is no compelling reason to make the software architecture depend permanently on any one mathematical curve. Historical work has found power, logarithmic, hyperbolic, exponential-power and related functions capable of fitting forgetting data, and more recent broad reviews likewise find that no single curve describes all materials and timescales. citeturn256235search2turn256235search3turn256235search6turn256235search7

This is one reason a **replaceable memory-model interface** is preferable to hard-coding a single Ebbinghaus-style exponential “forgetting curve.” Even apparently good population-level power curves can partly emerge from averaging heterogeneous individual decay functions. citeturn256235search5turn256235search9

After every retrieval event, update the latent state. A successful, difficult retrieval should generally increase estimated stability more than an effortless immediately repeated retrieval; a failure should reduce the current estimate of retrievability and trigger relearning, while also yielding information about the learner/item parameters. This qualitative behavior is consistent with adaptive scheduling evidence and desirable-difficulty theory, though the precise transition equations should be learned and empirically validated rather than treated as cognitive law. citeturn475879search0turn295683search7

### Scheduling objective

Instead of asking “what interval multiplier should I use?”, formulate the scheduling problem as an optimization problem. One useful abstraction is

\[
\max_{\pi}
\quad
\mathbb E_\pi
\left[
\sum_{i,t}
V_i\,R_{i,t}
-\lambda C_\text{review}
-\mu C_\text{failure}
\right],
\]

subject to constraints on available study time, daily workload and any required retention horizon.

An equivalent product-friendly formulation is:

\[
\text{minimize expected review cost}
\quad
\text{subject to}
\quad
P(\text{recall at required time}) \ge \rho.
\]

This is closely aligned with the logic of optimal-control and stochastic-shortest-path work, which explicitly balances memory outcomes against review cost. citeturn292815search3turn331811search0

For each item, the scheduler can therefore select the next review date approximately where

\[
R_i(t_\text{next}) = \rho_i.
\]

The crucial design choice is that \(\rho_i\), the target retention probability, does **not** have to be globally identical. FSRS-style systems expose a desired-retention setting precisely because raising the target increases workload. citeturn345938search0

A robust product could set \(\rho_i\) according to the cost of forgetting. Medication facts for a medical exam, safety procedures, a user’s explicitly marked “must know” material, and trivia need not have the same target. The memory model should estimate what is likely to happen; the product policy should decide how much forgetting is acceptable.

### Cold start and personalization

At cold start there is too little learner-specific data to estimate a reliable forgetting model. The appropriate statistical design is therefore **hierarchical shrinkage**: begin with population-level priors estimated across users and item/content classes, then gradually shift weight toward learner-specific and item-specific parameters as observations accumulate. Personalized review has experimentally outperformed one-size-fits-all spaced review, but such personalization necessarily depends on accumulating performance evidence. citeturn292815search1

Content features can improve cold-start prediction. HLR demonstrated that linguistic/item features can help predict memory half-life in a second-language setting, while modern memory models can likewise use content category, item format, prior familiarity, and semantic similarity as covariates. citeturn292815search0

The system should nevertheless preserve uncertainty. A newly introduced item with little data should not receive an extremely long interval merely because a population model predicts that it is easy. Exploration and conservative early scheduling are statistically sensible until individual performance confirms the estimate.

### Irregular use and missed reviews

A good scheduler should not assume compliance with its own due dates. The state should always be updated from the **actual elapsed time**, actual retrieval outcome and actual history. This is one practical advantage of probabilistic memory models over fixed box systems or rigid interval chains. FSRS documentation specifically emphasizes modeling elapsed review history and is designed to handle delayed reviews via updated retrievability rather than pretending the scheduled review happened on time. citeturn898743search3

When a user returns after a long absence, the system should recompute \(R\) for every item and prioritize according to expected utility rather than simply dumping every overdue card into an undifferentiated backlog.

## Review interaction, retention targets, and learning beyond flashcards

### Review UX should be optimized for retrieval quality

The strongest default review interaction is a **free or cued recall attempt before revealing the answer**. Recognition can be used when necessary, but recall tests generally create stronger retrieval practice than low-effort recognition tests. citeturn421940search2turn421940search7

The useful signals are richer than a four-button “Again/Hard/Good/Easy” rating. The engine should ideally record objective correctness, whether hints were used, response latency, confidence, partial-credit structure, and the nature of the error. Response time has been successfully exploited as a measure of learning strength in adaptive scheduling experiments. citeturn475879search0turn475879search1

Self-ratings should therefore be treated as **noisy observations**, not ground truth. A learner who recognizes an answer after seeing it may report “easy” despite having failed retrieval, and metacognitive judgments can diverge from actual delayed performance. Karpicke and Roediger found that learners’ predictions of later performance were poorly aligned with actual retention in their retrieval-practice experiments. citeturn421940search3

After failure, show the correct response and enough explanation to repair the representation. For conceptual material, that may mean a worked explanation or contrast with a confusable alternative rather than merely displaying a short answer. Feedback is especially valuable following erroneous retrieval. citeturn295683search6

### Choosing a target retention probability

A target around **0.85–0.90** is a reasonable engineering starting point for ordinary factual learning, but it should be treated as an initial policy choice rather than a scientifically established universal optimum. Anki’s FSRS documentation currently defaults to 90% and notes that review workload rises sharply at very high desired retention, especially as the target approaches 100%. citeturn345938search0

The theoretically correct target depends on the relative costs of review, failure and forgetting. If failure is harmless and study time is scarce, a lower target may maximize total information retained across a large corpus. If forgetting a particular fact is costly, a higher target is justified. This cost–benefit framing is directly compatible with optimal-control approaches to spaced repetition. citeturn292815search3turn292815search4

It may also be sensible to increase the target temporarily before a known high-stakes deadline. Cepeda et al.’s findings demonstrate that spacing interacts with the desired retention horizon, so scheduling should explicitly know whether the learner is optimizing indefinite maintenance, a test in three weeks, or recall a year from now. citeturn421940search1

### Conceptual knowledge and transfer

Spaced retrieval is not restricted to arbitrary word pairs. Rawson and Dunlosky’s successive-relearning experiments used key-term definitions and conceptual material, while retrieval-practice experiments using prose have shown benefits for inference and transfer. citeturn295683search2turn475879search8

But transfer is weaker and less automatic than simple retention. A meta-analysis covering 192 transfer effect sizes from 122 experiments found an average transfer benefit of retrieval practice of approximately \(d=0.40\), with major moderation by the relationship between practice and target tasks, successful initial retrieval, and elaboration. DOI: **10.1037/bul0000151**, published July 2018. citeturn775014search4

Therefore conceptual learning should not be modeled as “memorize one canonical answer.” A concept may require several retrieval surfaces: definition, example generation, explanation, discrimination from nearby concepts, causal reasoning, and application to a novel case. The engine can share a higher-level concept state across those prompts while retaining prompt-specific memory states.

### Skills and perceptual learning

The principle of distributed practice also appears in motor and perceptual learning, but the state variable is no longer simply verbal recall probability. Distributed motor practice can outperform massed practice, while adaptive response-time sequencing has improved perceptual category learning and generalization to novel exemplars. citeturn475879search7turn475879search5

For these domains, the architecture should expose a generic **learning-state interface** but allow task-specific performance models. For a procedural skill, state might include accuracy, fluency and error type; for perceptual classification, discrimination accuracy and response latency; for programming or mathematics, solution success, hints, subskill mastery and transfer performance. Treating all of those outcomes as if they were binary flashcard recall would throw away important information.

### Interference and semantic structure

Related items should not necessarily be scheduled independently. Interleaving research shows that contrasting confusable categories can improve discrimination, especially when categories are highly similar. citeturn295683search3

A mature engine should therefore eventually model a graph of semantic or prerequisite relationships. If a learner repeatedly confuses mitosis and meiosis, French *avoir* and *être*, or two visually similar diagnostic categories, the useful intervention may be a contrastive retrieval trial rather than merely shortening both independent card intervals.

This is a major reason to separate **memory scheduling** from **instructional sequencing**. The first estimates forgetting; the second selects pedagogically useful contrasts, prerequisite chains and transfer tasks.

## How to evaluate the engine scientifically

Prediction accuracy is necessary but insufficient. A serious evaluation program should distinguish **forecasting**, **learning efficiency**, and **causal educational outcomes**.

For recall prediction, evaluate temporally held-out events using proper probabilistic metrics such as log loss or Brier score, plus calibration curves. If the model says “80% retrievable” for 10,000 reviews, roughly 80% should be successful. FSRS benchmarks appropriately emphasize held-out recall prediction and calibration-style metrics, although their exact benchmark methodology is an open-source engineering benchmark rather than an independent clinical-style validation study. citeturn345938search2

Also report calibration by learner, item age, number of prior reviews, content type, overdue duration and predicted-probability band. Aggregate accuracy can conceal severe miscalibration in the exact regions where scheduling decisions occur.

For educational performance, the central measure should be **retention achieved per unit cost**, not raw accuracy alone. Useful outcomes include delayed recall at prespecified horizons, review count, total active study time, failure rate, response latency, relearning speed, transfer to novel questions and long-run knowledge maintained per minute. Pavlik and Anderson explicitly framed scheduling in terms of long-term learning gain per unit practice time, while Rawson and Dunlosky measured both durability and practice cost. citeturn292815search2turn295683search2

The critical validation should be a **prospective randomized trial**. Randomize learners, or preferably learner–item blocks within learners where contamination is manageable, among schedulers such as legacy SM-2, the proposed DSR-style scheduler, and an alternative adaptive model. Hold total available study time approximately constant or explicitly measure it. Pre-register retention horizons—for example one week, one month, three months and six months—and test material independently of the scheduler’s own review questions. This avoids rewarding a scheduler merely because its evaluation resembles its training interaction.

A particularly informative trial would compare algorithms along an **isoretention frontier**. Rather than asking only which group remembers more, estimate how many reviews or minutes each algorithm requires to maintain, say, 80%, 85%, 90% and 95% delayed recall. This directly answers the product question that users care about: “How much study time does the algorithm save for a given level of retained knowledge?” The current FSRS prediction benchmarks do not by themselves answer that causal question. citeturn345938search2turn898743search4

Long-term studies should include deliberately missed sessions and irregular learners, because real-world robustness is part of scheduler quality. They should also stratify by prior knowledge, age, material type, learner ability and item difficulty; both spacing and retrieval-practice effects vary across contexts, and many applied literatures remain disproportionately based on relatively narrow participant populations. citeturn775014search0turn775014search2

Finally, the system should retain an **experimental-policy layer** from the start. A small randomized exploration rate makes it possible to compare plausible intervals around the currently predicted optimum. Without controlled exploration, a production scheduler creates selective observational data: you only observe recall at the times chosen by the existing algorithm, which makes it difficult to determine what would have happened under different intervals. This is a general causal-identification problem for adaptive systems; optimal-control and data-driven scheduling frameworks make clear that prediction and policy learning are different tasks. citeturn292815search4turn331811search2

## Recommended default and research agenda

The most evidence-aligned first production design would use **a DSR/FSRS-like probabilistic memory model, not SM-2**, but would treat FSRS as a strong starting model rather than as settled cognitive truth. Each learner–item pair should have interpretable estimates of difficulty and stability, from which current retrievability is calculated. Population parameters provide cold-start priors; learner parameters are progressively personalized; actual elapsed time drives every update; and scheduling is performed by solving for the interval at which predicted recall reaches a chosen retention target. FSRS’s architecture is well suited to this because it explicitly separates difficulty, stability and retrievability and can fit parameters to individual review histories. citeturn898743search3turn345938search7

The **pedagogical layer** should require effortful retrieval rather than passive exposure, provide corrective feedback after failure, encourage repeated relearning across sessions, and support contrastive/interleaved presentation where discrimination matters. Those design choices rest on a substantially broader causal literature than any particular scheduler. citeturn421940search2turn295683search6turn295683search2turn295683search3

The **optimization layer** should not be hard-wired to “90% forever.” It should optimize a user- or product-specific utility function incorporating retention horizon, importance of the knowledge, review cost and consequences of forgetting. This moves the system from a heuristic interval calculator toward the kind of explicit decision-theoretic formulation developed in optimal-control and stochastic-shortest-path research. citeturn292815search3turn331811search0

For highly structured educational domains with substantial response-time information, an **ARTS-like or ACT-R-style adaptive model** is a serious alternative. Both have prospective evidence showing advantages of adaptive timing, and Pavlik–Anderson in particular explicitly optimizes learning gain against practice cost. citeturn292815search2turn475879search0

For language-learning products with massive feature-rich datasets, **half-life regression or a richer learned hazard model** remains attractive because linguistic and item-level covariates can materially improve cold-start prediction. HLR is peer-reviewed and operationally demonstrated, although its predictive performance on modern Anki benchmarks is weaker than FSRS-family models. citeturn292815search0turn345938search2

For research-oriented systems willing to invest in more sophisticated decision modeling, **MEMORIZE or stochastic-shortest-path formulations** offer the cleanest theoretical connection between memory prediction, user goals and review cost. Their main limitation is that mathematical optimality is conditional on the assumed memory dynamics and cost function. citeturn292815search3turn331811search2

There is **no demonstrated universally best spaced-repetition algorithm**. The evidence supports a hierarchy of confidence. There is high confidence that spacing, active retrieval and repeated relearning improve long-term retention; high-to-moderate confidence that personalized adaptive schedules can outperform fixed schedules; good evidence that modern probabilistic models predict recall better than simple heuristics; and substantially weaker evidence that the current winner on a retrospective recall benchmark must therefore produce the best long-term educational outcome across domains. citeturn421940search0turn421940search2turn292815search1turn475879search0turn345938search2

The largest open questions are consequently not “what interval multiplier should we use?” but **how to connect recall prediction to meaningful learning objectives**. The field still needs large independent randomized comparisons of modern schedulers; better models of conceptual and relational knowledge; principled treatment of interference between related memories; joint optimization of spacing and interleaving; models that distinguish accessibility from genuine understanding; adaptive retention targets; robust treatment of changing motivation and study availability; and evidence about whether sophisticated personalization continues to pay off at multi-year horizons. Recent classroom meta-analytic work itself calls for more adaptive-spacing research and emphasizes that effects depend on learner, content, timing and cognitive process rather than on a universally fixed schedule. citeturn775014search8

The strongest practical principle is therefore: **build the engine around probabilistic memory state and explicit objectives, but build the product around retrieval, feedback and successive relearning**. The scheduler should remain replaceable. That design respects what cognitive science has established, takes advantage of the best modern modeling work, and leaves room for prospective experiments to determine what actually improves retention in your own users rather than prematurely enshrining one algorithm as “the” theory of human memory.