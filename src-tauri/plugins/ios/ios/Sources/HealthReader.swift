import Foundation
import HealthKit

/// Reads HealthKit into daily summaries (spec 生産性 §1.2). Never writes to HealthKit.
final class HealthReader {
  let store = HKHealthStore()
  private var observers: [HKObserverQuery] = []

  /// Every type this iOS knows from the generated list, plus workouts and State of Mind.
  lazy var readTypes: Set<HKObjectType> = {
    var types = Set<HKObjectType>()
    for (id, _) in healthQuantityTypes where !HealthReader.unreadable.contains(id) {
      if let t = HKObjectType.quantityType(forIdentifier: HKQuantityTypeIdentifier(rawValue: id)) { types.insert(t) }
    }
    for (id, _) in healthCategoryTypes {
      if let t = HKObjectType.categoryType(forIdentifier: HKCategoryTypeIdentifier(rawValue: id)) { types.insert(t) }
    }
    types.insert(HKObjectType.workoutType())
    if #available(iOS 18.0, *) { types.insert(HKObjectType.stateOfMindType()) }
    return types
  }()

  /// Types in the SDK list that HealthKit refuses to authorize for reading.
  static let unreadable: Set<String> = ["HKQuantityTypeIdentifierNikeFuel"]

  /// The types the background delivery watches: the ones the analysis shows first.
  private var watched: [HKSampleType] {
    [HKQuantityType(.stepCount), HKQuantityType(.heartRate), HKQuantityType(.activeEnergyBurned), HKCategoryType(.sleepAnalysis)]
  }

  func status(_ done: @escaping (String) -> Void) {
    guard HKHealthStore.isHealthDataAvailable() else { return done("unavailable") }
    store.getRequestStatusForAuthorization(toShare: [], read: readTypes) { status, _ in
      done(status == .unnecessary ? "unnecessary" : "shouldRequest")
    }
  }

  func request(_ done: @escaping (Error?) -> Void) {
    store.requestAuthorization(toShare: [], read: readTypes) { _, error in done(error) }
  }

  /// Observer queries for `watched`, with background delivery. `changed` runs on every report
  /// (also once right after starting); the caller decides how often to read.
  ///
  /// The completion handler of each report is kept until `readDone()` (the app read and wrote) or
  /// `finishTimeout` seconds, so iOS keeps a woken app running while it reads.
  func observe(_ changed: @escaping () -> Void) {
    guard observers.isEmpty, HKHealthStore.isHealthDataAvailable() else { return }
    for type in watched {
      let q = HKObserverQuery(sampleType: type, predicate: nil) { [weak self] _, finish, error in
        guard let self = self, error == nil else {
          finish()
          return
        }
        self.finishLock.lock()
        self.pendingFinishes.append(finish)
        self.finishLock.unlock()
        DispatchQueue.global().asyncAfter(deadline: .now() + HealthReader.finishTimeout) { [weak self] in
          self?.readDone()
        }
        changed()
      }
      store.execute(q)
      observers.append(q)
      store.enableBackgroundDelivery(for: type, frequency: .immediate) { _, _ in }
    }
  }

  private let finishLock = NSLock()
  private var pendingFinishes: [() -> Void] = []
  /// Seconds a background delivery waits for the app's read before telling HealthKit it is done.
  static let finishTimeout: Double = 25

  /// The app read and wrote (or decided not to read): tell HealthKit every kept report is handled.
  func readDone() {
    finishLock.lock()
    let all = pendingFinishes
    pendingFinishes = []
    finishLock.unlock()
    all.forEach { $0() }
  }

  /// Set once the person was asked: from then on the observers start at plugin load, early enough
  /// for a background launch by HealthKit.
  static let askedKey = "powertodo.health.asked"
  static var asked: Bool {
    get { UserDefaults.standard.bool(forKey: askedKey) }
    set { UserDefaults.standard.set(newValue, forKey: askedKey) }
  }

  // MARK: reading

  struct Reading: Encodable {
    var days: [Day]
    var sleep: [SleepSample]
  }
  struct Day: Encodable {
    var date: String
    var q: [String: Quantity] = [:]
    var c: [String: Category] = [:]
    var workouts: [String: Workout] = [:]
    var mind: Mind?
  }
  struct Quantity: Encodable { var unit: String; var sum: Double?; var avg: Double?; var min: Double?; var max: Double? }
  struct Category: Encodable { var count: Int; var minutes: Double? }
  struct Workout: Encodable { var count: Int; var minutes: Double }
  struct Mind: Encodable { var count: Int; var valence: Double }
  struct SleepSample: Encodable { var stage: String; var start: String; var end: String }

  private static let dayFormat: DateFormatter = {
    let f = DateFormatter()
    f.calendar = Calendar(identifier: .gregorian)
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd"
    return f
  }()
  private static let timeFormat: DateFormatter = {
    let f = DateFormatter()
    f.calendar = Calendar(identifier: .gregorian)
    f.locale = Locale(identifier: "en_US_POSIX")
    f.dateFormat = "yyyy-MM-dd'T'HH:mm:ss"
    return f
  }()

  /// The last `days` days (today included), in the device's calendar and time zone.
  /// Throws on a failed query (for example the protected data closed while the phone locked): a
  /// partial reading would replace good days in the file.
  func read(days: Int) async throws -> Reading {
    let cal = Calendar.current
    let end = Date()
    let start = cal.date(byAdding: .day, value: -(days - 1), to: cal.startOfDay(for: end))!
    var byDay: [String: Day] = [:]
    func day(_ d: Date) -> String { HealthReader.dayFormat.string(from: d) }
    func touch(_ key: String, _ edit: (inout Day) -> Void) {
      var d = byDay[key] ?? Day(date: key)
      edit(&d)
      byDay[key] = d
    }

    let quantityTypes = readTypes.compactMap { $0 as? HKQuantityType }
    let units: [HKQuantityType: HKUnit] = await withCheckedContinuation { cont in
      store.preferredUnits(for: Set(quantityTypes)) { units, _ in cont.resume(returning: units) }
    }
    for type in quantityTypes {
      guard let unit = units[type] else { continue }
      let cumulative = type.aggregationStyle == .cumulative
      let options: HKStatisticsOptions = cumulative ? .cumulativeSum : [.discreteAverage, .discreteMin, .discreteMax]
      for s in try await statistics(type, options: options, from: start, to: end) {
        let key = day(s.startDate)
        let q: Quantity
        if cumulative {
          guard let sum = s.sumQuantity() else { continue }
          q = Quantity(unit: unit.unitString, sum: sum.doubleValue(for: unit))
        } else {
          guard let avg = s.averageQuantity() else { continue }
          q = Quantity(unit: unit.unitString, avg: avg.doubleValue(for: unit),
                       min: s.minimumQuantity()?.doubleValue(for: unit), max: s.maximumQuantity()?.doubleValue(for: unit))
        }
        touch(key) { $0.q[type.identifier] = q }
      }
    }

    var sleep: [SleepSample] = []
    for type in readTypes.compactMap({ $0 as? HKCategoryType }) {
      let found = try await samples(type, from: cal.date(byAdding: .day, value: -1, to: start)!, to: end)
      if type == HKCategoryType(.sleepAnalysis) {
        for case let s as HKCategorySample in found {
          guard let stage = HealthReader.stage(s.value) else { continue }
          sleep.append(SleepSample(stage: stage, start: HealthReader.timeFormat.string(from: s.startDate), end: HealthReader.timeFormat.string(from: s.endDate)))
        }
        continue
      }
      for s in found where s.startDate >= start {
        let key = day(s.startDate)
        let minutes = type == HKCategoryType(.mindfulSession) ? s.endDate.timeIntervalSince(s.startDate) / 60 : nil
        touch(key) {
          var c = $0.c[type.identifier] ?? Category(count: 0, minutes: minutes == nil ? nil : 0)
          c.count += 1
          if let m = minutes { c.minutes = (c.minutes ?? 0) + m }
          $0.c[type.identifier] = c
        }
      }
    }

    for case let w as HKWorkout in try await samples(HKObjectType.workoutType(), from: start, to: end) {
      let name = String(w.workoutActivityType.rawValue)
      touch(day(w.startDate)) {
        var x = $0.workouts[name] ?? Workout(count: 0, minutes: 0)
        x.count += 1
        x.minutes += w.duration / 60
        $0.workouts[name] = x
      }
    }

    if #available(iOS 18.0, *) {
      for case let m as HKStateOfMind in try await samples(HKObjectType.stateOfMindType(), from: start, to: end) {
        touch(day(m.startDate)) {
          let cur = $0.mind ?? Mind(count: 0, valence: 0)
          let n = cur.count + 1
          $0.mind = Mind(count: n, valence: (cur.valence * Double(cur.count) + m.valence) / Double(n))
        }
      }
    }
    return Reading(days: byDay.values.sorted { $0.date < $1.date }, sleep: sleep)
  }

  /// HKCategoryValueSleepAnalysis to the stage names of `metrics::SleepStage`.
  static func stage(_ value: Int) -> String? {
    switch HKCategoryValueSleepAnalysis(rawValue: value) {
    case .inBed: return "inBed"
    case .asleepUnspecified: return "asleep"
    case .awake: return "awake"
    case .asleepCore: return "core"
    case .asleepDeep: return "deep"
    case .asleepREM: return "rem"
    default: return nil
    }
  }

  /// `HKError.errorNoData` is no data, not a failure.
  private static func isNoData(_ error: Error) -> Bool {
    (error as? HKError)?.code == .errorNoData
  }

  private func statistics(_ type: HKQuantityType, options: HKStatisticsOptions, from: Date, to: Date) async throws -> [HKStatistics] {
    try await withCheckedThrowingContinuation { cont in
      let q = HKStatisticsCollectionQuery(
        quantityType: type, quantitySamplePredicate: HKQuery.predicateForSamples(withStart: from, end: to),
        options: options, anchorDate: from, intervalComponents: DateComponents(day: 1))
      q.initialResultsHandler = { _, result, error in
        if let error = error, !HealthReader.isNoData(error) {
          cont.resume(throwing: error)
          return
        }
        var out: [HKStatistics] = []
        result?.enumerateStatistics(from: from, to: to) { s, _ in out.append(s) }
        cont.resume(returning: out)
      }
      store.execute(q)
    }
  }

  private func samples(_ type: HKSampleType, from: Date, to: Date) async throws -> [HKSample] {
    try await withCheckedThrowingContinuation { cont in
      let q = HKSampleQuery(
        sampleType: type, predicate: HKQuery.predicateForSamples(withStart: from, end: to),
        limit: HKObjectQueryNoLimit, sortDescriptors: nil
      ) { _, result, error in
        if let error = error, !HealthReader.isNoData(error) {
          cont.resume(throwing: error)
        } else {
          cont.resume(returning: result ?? [])
        }
      }
      store.execute(q)
    }
  }
}
